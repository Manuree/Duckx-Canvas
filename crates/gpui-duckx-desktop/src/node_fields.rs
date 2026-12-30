//! Composable Item-Builder sub-components (`NodeField` & `NodeItem`) for [`NodeCard`](crate::node_card::NodeCard).
//!
//! Wraps `gpui-duckx-primitives` widgets so node bodies share consistent labels, density sizing,
//! Nested Curves spacing, automatic socket-driven state, reset-to-default buttons, and pointer
//! event isolation.

use std::ops::RangeInclusive;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardItem, FocusHandle, IntoElement, MouseButton, ParentElement, Pixels,
    Point, RenderOnce, SharedString, Styled, Window, canvas, div, fill, point, px, relative, size,
};
use gpui_duckx_primitives::{
    Badge, Button, ButtonSize, ButtonVariant, Checkbox, ColorPicker, Divider, Dropdown,
    DropdownItem, DropdownOption, Frame, Icon, IconVariant, NumberInput, ProgressBar, Row,
    SegmentedControl, SegmentedOption, SegmentedOrientation, Slider, SurfaceKind, Switch, Text,
    TextInput, Tooltip, VectorInput, VectorOrientation, to_hsla,
};
use gpui_duckx_theme::{Color, ColorFill, Density, Elevation, FrameTier, LinearGradient, Theme};

use crate::nodes::{DrivenBadge, SocketDefUi, SocketDirectionUi, SocketTypeUi};

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type BoolCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type IntCallback = Rc<dyn Fn(i32, &mut Window, &mut App)>;
type FloatCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type IndexCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type TextCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
type SharedCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type VoidCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type ColorCallback = Rc<dyn Fn(Color, &mut Window, &mut App)>;
type FillCallback = Rc<dyn Fn(ColorFill, &mut Window, &mut App)>;
type GradientCallback = Rc<dyn Fn(LinearGradient, &mut Window, &mut App)>;
type VecFloatCallback = Rc<dyn Fn(Vec<f32>, &mut Window, &mut App)>;
type RangeCallback = Rc<dyn Fn((f32, f32), &mut Window, &mut App)>;
pub(crate) type FieldContextMenuCallback = Rc<dyn Fn(NodeFieldContextMenu, &mut Window, &mut App)>;
pub(crate) type ExposeSocketCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

/// Right-click event payload emitted by editable [`NodeField`] items inside [`NodeCard`](crate::node_card::NodeCard).
#[derive(Clone, Debug)]
pub struct NodeFieldContextMenu {
    pub key: SharedString,
    pub socket_key: Option<SharedString>,
    pub driven: bool,
    pub position: Point<Pixels>,
}

/// Label placement mode for a [`NodeField`] row inside [`NodeCard`](crate::node_card::NodeCard).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeFieldLayout {
    /// Label aligned left (with optional shared `label_width`) and control aligned right.
    #[default]
    Inline,
    /// Label header row above a full-width control (default for vectors, ranges, matrices, previews).
    Stacked,
    /// Label embedded inside the control when supported (`NumberInput`, `ColorPicker`), falling back to `Inline`.
    Embedded,
}

/// Visual control style for [`NodeBool`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeBoolStyle {
    #[default]
    Switch,
    Checkbox,
    ToggleButton,
}

/// Visual presentation mode for [`NodeFloat`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeFloatPresentation {
    #[default]
    NumberField,
    Slider,
    SliderWithInput,
}

/// Semantic severity tone for [`NodeStatus`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeStatusKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
    Driven,
}

impl NodeStatusKind {
    fn default_icon_and_color(self, theme: &Theme) -> (&'static str, Color) {
        match self {
            NodeStatusKind::Info => ("info-circle", theme.status.info),
            NodeStatusKind::Success => ("circle-check", theme.status.success),
            NodeStatusKind::Warning => ("alert-triangle", theme.status.warning),
            NodeStatusKind::Error => ("alert-circle", theme.status.error),
            NodeStatusKind::Driven => ("link", theme.node.driven_fg),
        }
    }
}

/// File-extension filter descriptor for [`NodeFilePath`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeFileFilter {
    pub label: SharedString,
    pub extensions: Vec<SharedString>,
}

impl NodeFileFilter {
    pub fn new<I>(label: impl Into<SharedString>, extensions: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<SharedString>,
    {
        Self {
            label: label.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
        }
    }
}

/// Clamps an updated lower range bound to `[bounds.start(), cur_max - min_gap]`.
pub fn clamp_range_min(
    next_min: f32,
    cur_max: f32,
    bounds: &RangeInclusive<f32>,
    min_gap: f32,
) -> (f32, f32) {
    let lo = *bounds.start();
    let hi = *bounds.end();
    let gap = min_gap.max(0.0);
    let max_clamped = cur_max.clamp(lo, hi);
    let upper = (max_clamped - gap).max(lo);
    (next_min.clamp(lo, upper), max_clamped)
}

/// Clamps an updated upper range bound to `[cur_min + min_gap, bounds.end()]`.
pub fn clamp_range_max(
    cur_min: f32,
    next_max: f32,
    bounds: &RangeInclusive<f32>,
    min_gap: f32,
) -> (f32, f32) {
    let lo = *bounds.start();
    let hi = *bounds.end();
    let gap = min_gap.max(0.0);
    let min_clamped = cur_min.clamp(lo, hi);
    let lower = (min_clamped + gap).min(hi);
    (min_clamped, next_max.clamp(lower, hi))
}

#[derive(Clone, Debug)]
struct FieldMeta {
    key: SharedString,
    state_key: Option<SharedString>,
    label: Option<SharedString>,
    show_label: bool,
    socket_key: Option<SharedString>,
    tooltip: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    driven: bool,
    driven_by: Option<SharedString>,
    disabled: bool,
    visible: bool,
    layout: NodeFieldLayout,
    /// Stacked shell grows and its control fills the free height.
    fill_height: bool,
}

impl FieldMeta {
    /// Label that occupies the shared inline column on [`NodeCard`](crate::node_card::NodeCard).
    fn shared_inline_label(&self, hide_outer: bool) -> Option<SharedString> {
        if hide_outer || !self.visible || !self.show_label {
            return None;
        }
        let label = self.label.as_ref()?;
        if label.is_empty() {
            return None;
        }
        match self.layout {
            NodeFieldLayout::Stacked => None,
            NodeFieldLayout::Inline | NodeFieldLayout::Embedded => Some(label.clone()),
        }
    }

    fn new(key: impl Into<SharedString>, default_layout: NodeFieldLayout) -> Self {
        let key: SharedString = key.into();
        Self {
            label: Some(key.clone()),
            socket_key: Some(key.clone()),
            key,
            state_key: None,
            show_label: true,
            tooltip: None,
            tooltip_description: None,
            driven: false,
            driven_by: None,
            disabled: false,
            visible: true,
            layout: default_layout,
            fill_height: false,
        }
    }

    fn state_key(&self) -> &SharedString {
        self.state_key.as_ref().unwrap_or(&self.key)
    }
}

macro_rules! impl_common_field_builders {
    ($ty:ty) => {
        impl $ty {
            /// Overrides the key used for GPUI element / keyed widget state IDs while keeping
            /// the field's logical `key` (for context-menu param actions, e.g. `"color"` vs `"gradient"`).
            pub fn state_key(mut self, key: impl Into<SharedString>) -> Self {
                self.meta.state_key = Some(key.into());
                self
            }

            pub fn label(mut self, label: impl Into<SharedString>) -> Self {
                self.meta.label = Some(label.into());
                self
            }

            pub fn show_label(mut self, show: bool) -> Self {
                self.meta.show_label = show;
                self
            }

            pub fn socket_key(mut self, key: Option<SharedString>) -> Self {
                self.meta.socket_key = key;
                self
            }

            pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
                self.meta.tooltip = Some(title.into());
                self
            }

            pub fn tooltip_description(mut self, description: impl Into<SharedString>) -> Self {
                self.meta.tooltip_description = Some(description.into());
                self
            }

            pub fn driven(mut self, driven: bool) -> Self {
                self.meta.driven = driven;
                self
            }

            pub fn driven_by(mut self, source: impl Into<SharedString>) -> Self {
                self.meta.driven_by = Some(source.into());
                self
            }

            pub fn disabled(mut self, disabled: bool) -> Self {
                self.meta.disabled = disabled;
                self
            }

            pub fn visible(mut self, visible: bool) -> Self {
                self.meta.visible = visible;
                self
            }

            pub fn layout(mut self, layout: NodeFieldLayout) -> Self {
                self.meta.layout = layout;
                self
            }

            pub fn inline(self) -> Self {
                self.layout(NodeFieldLayout::Inline)
            }

            pub fn stacked(self) -> Self {
                self.layout(NodeFieldLayout::Stacked)
            }

            pub fn embedded(self) -> Self {
                self.layout(NodeFieldLayout::Embedded)
            }
        }
    };
}

/// Parent context propagated from [`NodeCard`](crate::node_card::NodeCard) into every [`NodeItem`].
#[derive(Clone, Copy)]
pub(crate) struct NodeFieldContext<'a> {
    pub node_id: &'a SharedString,
    pub theme: &'a Theme,
    pub popover_theme: &'a Theme,
    pub density: Density,
    pub label_width: Option<Pixels>,
    pub connected_inputs: &'a [SocketDefUi],
    pub driven_sources: &'a [(SharedString, SharedString)],
    pub node_disabled: bool,
    pub pass_through_clicks: bool,
    pub on_field_context_menu: Option<&'a FieldContextMenuCallback>,
    /// Sockets that may show a Pin / Unpin control.
    pub expose_sockets: &'a [SharedString],
    /// Sockets already published on the enclosing group.
    pub exposed_sockets: &'a [SharedString],
    pub on_expose_socket: Option<&'a ExposeSocketCallback>,
}

impl<'a> NodeFieldContext<'a> {
    pub fn field_id(&self, key: &SharedString) -> SharedString {
        SharedString::from(format!("{}-{}", self.node_id, key))
    }

    pub fn resolve_driven(
        &self,
        socket_key: Option<&SharedString>,
        explicit_driven: bool,
        explicit_source: Option<&SharedString>,
    ) -> (bool, Option<SharedString>) {
        let connected = socket_key.is_some_and(|k| {
            self.connected_inputs
                .iter()
                .any(|s| s.dir == SocketDirectionUi::Input && s.connected && &s.key == k)
        });
        let driven = explicit_driven || connected;
        let source = explicit_source.cloned().or_else(|| {
            socket_key.and_then(|k| {
                self.driven_sources
                    .iter()
                    .find(|(sk, _)| sk == k)
                    .map(|(_, src)| src.clone())
            })
        });
        (driven, source)
    }

    fn without_fixed_label_width(&self) -> Self {
        Self {
            node_id: self.node_id,
            theme: self.theme,
            popover_theme: self.popover_theme,
            density: self.density,
            label_width: None,
            connected_inputs: self.connected_inputs,
            driven_sources: self.driven_sources,
            node_disabled: self.node_disabled,
            pass_through_clicks: self.pass_through_clicks,
            on_field_context_menu: self.on_field_context_menu,
            expose_sockets: self.expose_sockets,
            exposed_sockets: self.exposed_sockets,
            on_expose_socket: self.on_expose_socket,
        }
    }
}

fn build_expose_button(
    ctx: &NodeFieldContext<'_>,
    meta: &FieldMeta,
    field_id: &SharedString,
) -> Option<AnyElement> {
    if ctx.pass_through_clicks || ctx.node_disabled {
        return None;
    }
    let cb = ctx.on_expose_socket?;
    let key = meta.socket_key.as_ref()?;
    if !ctx.expose_sockets.iter().any(|candidate| candidate == key) {
        return None;
    }
    let exposed = ctx.exposed_sockets.iter().any(|published| published == key);
    let label: SharedString = if exposed {
        "Unpin".into()
    } else {
        "Pin".into()
    };
    let tip: SharedString = if exposed {
        "Remove from group".into()
    } else {
        "Expose on the group".into()
    };
    let key = key.clone();
    let cb = cb.clone();
    Some(
        Button::new(label.clone())
            .id(SharedString::from(format!("{field_id}-expose")))
            .small()
            .ghost()
            .selected(exposed)
            .tooltip(tip)
            .on_click(move |window, cx| cb(key.clone(), window, cx))
            .theme(ctx.theme.clone())
            .density(ctx.density)
            .into_any_element(),
    )
}

fn wrap_control_interaction(
    el: AnyElement,
    pass_through_clicks: bool,
    flex_fill: bool,
) -> AnyElement {
    div()
        .when(flex_fill, |d| d.flex_1().min_w_0())
        .when(!flex_fill, |d| d.w_full().min_w_0())
        .when(!pass_through_clicks, |d| {
            d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        })
        .child(el)
        .into_any_element()
}

fn build_reset_button(
    id: SharedString,
    cb: ActionCallback,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    Button::icon_square("arrow-back-up")
        .id(id)
        .small()
        .ghost()
        .tooltip("Reset to default")
        .on_click(move |w, cx| cb(w, cx))
        .theme(theme.clone())
        .density(density)
        .into_any_element()
}

fn attach_tooltip(
    mut d: gpui::Stateful<gpui::Div>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    theme: Theme,
    density: Density,
) -> gpui::Stateful<gpui::Div> {
    if let Some(tip) = title {
        d = d.tooltip(move |_, cx| {
            let mut t = Tooltip::new(tip.clone())
                .theme(theme.clone())
                .density(density);
            if let Some(ref desc) = description {
                t = t.description(desc.clone());
            }
            t.into_view(cx)
        });
    }
    d
}

fn effective_tooltip_pair(
    meta: &FieldMeta,
    driven: bool,
    driven_source: Option<&SharedString>,
) -> (Option<SharedString>, Option<SharedString>) {
    if driven {
        let title = driven_source
            .map(|src| SharedString::from(format!("Driven by {src}")))
            .or_else(|| meta.tooltip.clone())
            .or_else(|| Some("Driven by wire".into()));
        let desc = if driven_source.is_some() {
            meta.tooltip
                .clone()
                .or_else(|| meta.tooltip_description.clone())
        } else {
            meta.tooltip_description.clone()
        };
        (title, desc)
    } else {
        (meta.tooltip.clone(), meta.tooltip_description.clone())
    }
}

fn attach_field_context_menu<E: InteractiveElement>(
    el: E,
    ctx: &NodeFieldContext<'_>,
    meta: &FieldMeta,
    driven_resolved: bool,
    allow_context_menu: bool,
) -> E {
    if !allow_context_menu || ctx.pass_through_clicks {
        return el;
    }
    let Some(cb) = ctx.on_field_context_menu.cloned() else {
        return el;
    };
    let key = meta.key.clone();
    let socket_key = meta.socket_key.clone();
    el.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
        cx.stop_propagation();
        cb(
            NodeFieldContextMenu {
                key: key.clone(),
                socket_key: socket_key.clone(),
                driven: driven_resolved,
                position: ev.position,
            },
            window,
            cx,
        );
    })
}

#[allow(clippy::too_many_arguments)]
fn render_field_shell(
    ctx: &NodeFieldContext<'_>,
    meta: &FieldMeta,
    driven_resolved: bool,
    driven_source: Option<SharedString>,
    suppress_outer_label: bool,
    right_align_inline_control: bool,
    control_has_own_tooltip: bool,
    allow_context_menu: bool,
    reset_action: Option<ActionCallback>,
    extra_note: Option<(SharedString, Color)>,
    control: AnyElement,
) -> Option<AnyElement> {
    if !meta.visible {
        return None;
    }

    let theme = ctx.theme;
    let density = ctx.density;
    let gap = theme.frame.gap(FrameTier::Small);
    let field_id = ctx.field_id(meta.state_key());
    let display_label = if suppress_outer_label {
        None
    } else {
        meta.label
            .as_ref()
            .filter(|l| meta.show_label && !l.is_empty())
            .cloned()
    };
    let (tip_title, tip_desc) =
        effective_tooltip_pair(meta, driven_resolved, driven_source.as_ref());

    let reset_el = reset_action.map(|cb| {
        build_reset_button(
            SharedString::from(format!("{field_id}-reset")),
            cb,
            theme,
            density,
        )
    });

    let body: AnyElement = match meta.layout {
        NodeFieldLayout::Stacked => {
            let mut col = div().w_full().min_w_0().flex().flex_col().gap(px(gap));
            if meta.fill_height {
                col = col.flex_1().min_h_0();
            } else {
                // A height-locked card must not crush this row to 0. That zeroes the
                // SVG icons inside (Resize steppers, Output Image actions).
                col = col.flex_shrink_0();
            }

            let expose_el = build_expose_button(ctx, meta, &field_id);
            if display_label.is_some()
                || driven_resolved
                || reset_el.is_some()
                || expose_el.is_some()
            {
                let mut hdr = div()
                    .id(SharedString::from(format!("{field_id}-hdr")))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(gap));

                let left_label = if let Some(lbl) = display_label {
                    Text::new(lbl)
                        .xs()
                        .color(if driven_resolved {
                            theme.node.driven_fg
                        } else {
                            theme.text.secondary
                        })
                        .truncate()
                        .theme(theme.clone())
                        .into_any_element()
                } else {
                    div().into_any_element()
                };

                hdr = hdr.child(div().flex_1().min_w_0().overflow_hidden().child(left_label));

                let mut trailing = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap));

                if driven_resolved {
                    let badge_txt = driven_source.unwrap_or_else(|| "Driven".into());
                    trailing = trailing.child(
                        DrivenBadge::new(badge_txt)
                            .theme(theme.clone())
                            .density(density),
                    );
                }
                if let Some(expose) = expose_el {
                    trailing = trailing.child(expose);
                }
                if let Some(rst) = reset_el {
                    trailing = trailing.child(rst);
                }

                hdr = hdr.child(trailing);
                hdr = attach_tooltip(hdr, tip_title, tip_desc, theme.clone(), density);
                col = col.child(hdr);
            }

            if meta.fill_height {
                // Flex column so the preview's `flex_1` fills this shell, not just the wrapper.
                col = col.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .when(!ctx.pass_through_clicks, |d| {
                            d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        })
                        .child(control),
                );
            } else {
                col = col.child(wrap_control_interaction(
                    control,
                    ctx.pass_through_clicks,
                    false,
                ));
            }
            col = attach_field_context_menu(col, ctx, meta, driven_resolved, allow_context_menu);
            col.into_any_element()
        }
        NodeFieldLayout::Inline | NodeFieldLayout::Embedded => {
            let mut row = div()
                .id(SharedString::from(format!("{field_id}-row")))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(gap));

            if let Some(lbl) = display_label {
                let mut lbl_box = div()
                    .id(SharedString::from(format!("{field_id}-lbl")))
                    .when_some(ctx.label_width, |d, w| d.w(w).flex_shrink_0())
                    .when(ctx.label_width.is_none(), |d| d.flex_shrink_0())
                    .overflow_hidden()
                    .child(
                        Text::new(lbl)
                            .xs()
                            .color(if driven_resolved {
                                theme.node.driven_fg
                            } else {
                                theme.text.secondary
                            })
                            .truncate()
                            .theme(theme.clone()),
                    );
                lbl_box = attach_tooltip(lbl_box, tip_title, tip_desc, theme.clone(), density);
                row = row.child(lbl_box);
            } else if !control_has_own_tooltip {
                row = attach_tooltip(row, tip_title, tip_desc, theme.clone(), density);
            }

            let ctrl_inner = if right_align_inline_control {
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .child(control)
                    .into_any_element()
            } else {
                control
            };

            row = row.child(wrap_control_interaction(
                ctrl_inner,
                ctx.pass_through_clicks,
                true,
            ));
            if let Some(expose) = build_expose_button(ctx, meta, &field_id) {
                row = row.child(div().flex_shrink_0().child(expose));
            }
            if let Some(rst) = reset_el {
                row = row.child(div().flex_shrink_0().child(rst));
            }
            row = attach_field_context_menu(row, ctx, meta, driven_resolved, allow_context_menu);
            row.into_any_element()
        }
    };

    if let Some((note, note_color)) = extra_note {
        let mut note_wrap = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(theme.frame.medium.padding));
        if meta.fill_height {
            note_wrap = note_wrap.flex_1().min_h_0();
        } else {
            note_wrap = note_wrap.flex_shrink_0();
        }
        Some(
            note_wrap
                .child(body)
                .child(
                    Text::new(note)
                        .xs()
                        .color(note_color)
                        .truncate()
                        .theme(theme.clone()),
                )
                .into_any_element(),
        )
    } else {
        Some(body)
    }
}

/// Namespace of Item-Builder constructors for every supported node sub-component.
pub struct NodeField;

impl NodeField {
    pub fn button(key: impl Into<SharedString>, label: impl Into<SharedString>) -> NodeButton {
        NodeButton::new(key, label)
    }

    pub fn int(key: impl Into<SharedString>, value: i32, range: RangeInclusive<i32>) -> NodeInt {
        NodeInt::new(key, value, range)
    }

    pub fn float(
        key: impl Into<SharedString>,
        value: f32,
        range: RangeInclusive<f32>,
    ) -> NodeFloat {
        NodeFloat::new(key, value, range)
    }

    pub fn string(key: impl Into<SharedString>, value: impl Into<SharedString>) -> NodeString {
        NodeString::new(key, value)
    }

    pub fn bool(key: impl Into<SharedString>, value: bool) -> NodeBool {
        NodeBool::new(key, value)
    }

    pub fn dropdown(
        key: impl Into<SharedString>,
        items: Vec<DropdownItem>,
        selected: Option<SharedString>,
    ) -> NodeDropdown {
        NodeDropdown::new(key, items, selected)
    }

    pub fn dropdown_options(
        key: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected: Option<SharedString>,
    ) -> NodeDropdown {
        NodeDropdown::from_options(key, options, selected)
    }

    pub fn color(key: impl Into<SharedString>, color: Color) -> NodeColor {
        NodeColor::new(key, color)
    }

    pub fn color_fill(key: impl Into<SharedString>, fill: impl Into<ColorFill>) -> NodeColor {
        NodeColor::fill(key, fill)
    }

    pub fn vec2(
        key: impl Into<SharedString>,
        values: [f32; 2],
        range: RangeInclusive<f32>,
    ) -> NodeVector {
        NodeVector::vec2(key, values, range)
    }

    pub fn vec3(
        key: impl Into<SharedString>,
        values: [f32; 3],
        range: RangeInclusive<f32>,
    ) -> NodeVector {
        NodeVector::vec3(key, values, range)
    }

    pub fn vec4(
        key: impl Into<SharedString>,
        values: [f32; 4],
        range: RangeInclusive<f32>,
    ) -> NodeVector {
        NodeVector::vec4(key, values, range)
    }

    pub fn ivec2(
        key: impl Into<SharedString>,
        values: [i32; 2],
        range: RangeInclusive<i32>,
    ) -> NodeVector {
        NodeVector::ivec2(key, values, range)
    }

    pub fn segmented(
        key: impl Into<SharedString>,
        options: Vec<SegmentedOption>,
        selected: usize,
    ) -> NodeSegmented {
        NodeSegmented::new(key, options, selected)
    }

    pub fn range(
        key: impl Into<SharedString>,
        value: (f32, f32),
        bounds: RangeInclusive<f32>,
    ) -> NodeRange {
        NodeRange::new(key, value, bounds)
    }

    pub fn file_path(key: impl Into<SharedString>, path: impl Into<SharedString>) -> NodeFilePath {
        NodeFilePath::new(key, path)
    }

    pub fn matrix(
        key: impl Into<SharedString>,
        rows: usize,
        cols: usize,
        values: Vec<f32>,
    ) -> NodeMatrix {
        NodeMatrix::new(key, rows, cols, values)
    }

    pub fn display(key: impl Into<SharedString>, value: impl Into<SharedString>) -> NodeDisplay {
        NodeDisplay::new(key, value)
    }

    pub fn preview(key: impl Into<SharedString>, content: impl IntoElement) -> NodePreview {
        NodePreview::new(key, content)
    }

    pub fn progress(key: impl Into<SharedString>, value: f32) -> NodeProgress {
        NodeProgress::new(key, value)
    }

    pub fn status(
        key: impl Into<SharedString>,
        kind: NodeStatusKind,
        text: impl Into<SharedString>,
    ) -> NodeStatus {
        NodeStatus::new(key, kind, text)
    }

    pub fn section(key: impl Into<SharedString>, title: impl Into<SharedString>) -> NodeSection {
        NodeSection::new(key, title)
    }

    pub fn row(key: impl Into<SharedString>) -> NodeRow {
        NodeRow::new(key)
    }

    pub fn divider() -> NodeDivider {
        NodeDivider::new()
    }

    pub fn custom(key: impl Into<SharedString>, element: impl IntoElement) -> NodeCustom {
        NodeCustom::new(key, element)
    }
}

/// Union item stored inside [`NodeCard`](crate::node_card::NodeCard), [`NodeSection`], and [`NodeRow`].
pub enum NodeItem {
    Button(NodeButton),
    Int(NodeInt),
    Float(NodeFloat),
    String(NodeString),
    Bool(NodeBool),
    Dropdown(NodeDropdown),
    Color(NodeColor),
    Vector(NodeVector),
    Segmented(NodeSegmented),
    Range(NodeRange),
    FilePath(NodeFilePath),
    Matrix(NodeMatrix),
    Display(NodeDisplay),
    Preview(NodePreview),
    Progress(NodeProgress),
    Status(NodeStatus),
    Section(NodeSection),
    Row(NodeRow),
    Divider(NodeDivider),
    Custom(NodeCustom),
}

impl NodeItem {
    pub(crate) fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        match self {
            NodeItem::Button(item) => item.render_with_ctx(ctx),
            NodeItem::Int(item) => item.render_with_ctx(ctx),
            NodeItem::Float(item) => item.render_with_ctx(ctx),
            NodeItem::String(item) => item.render_with_ctx(ctx),
            NodeItem::Bool(item) => item.render_with_ctx(ctx),
            NodeItem::Dropdown(item) => item.render_with_ctx(ctx),
            NodeItem::Color(item) => item.render_with_ctx(ctx),
            NodeItem::Vector(item) => item.render_with_ctx(ctx),
            NodeItem::Segmented(item) => item.render_with_ctx(ctx),
            NodeItem::Range(item) => item.render_with_ctx(ctx),
            NodeItem::FilePath(item) => item.render_with_ctx(ctx),
            NodeItem::Matrix(item) => item.render_with_ctx(ctx),
            NodeItem::Display(item) => item.render_with_ctx(ctx),
            NodeItem::Preview(item) => item.render_with_ctx(ctx),
            NodeItem::Progress(item) => item.render_with_ctx(ctx),
            NodeItem::Status(item) => item.render_with_ctx(ctx),
            NodeItem::Section(item) => item.render_with_ctx(ctx),
            NodeItem::Row(item) => item.render_with_ctx(ctx),
            NodeItem::Divider(item) => item.render_with_ctx(ctx),
            NodeItem::Custom(item) => item.render_with_ctx(ctx),
        }
    }

    /// Collects visible inline labels that share [`NodeCard`](crate::node_card::NodeCard) `label_width`.
    pub(crate) fn collect_inline_shared_labels(&self, out: &mut Vec<SharedString>) {
        match self {
            NodeItem::Int(item) => {
                if let Some(label) = item
                    .meta
                    .shared_inline_label(item.meta.layout == NodeFieldLayout::Embedded)
                {
                    out.push(label);
                }
            }
            NodeItem::Float(item) => {
                let hide_outer = item.meta.layout == NodeFieldLayout::Embedded
                    && item.presentation != NodeFloatPresentation::Slider;
                if let Some(label) = item.meta.shared_inline_label(hide_outer) {
                    out.push(label);
                }
            }
            NodeItem::String(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Bool(item) => {
                let hide_outer = item.style == NodeBoolStyle::ToggleButton
                    && item.meta.layout == NodeFieldLayout::Embedded;
                if let Some(label) = item.meta.shared_inline_label(hide_outer) {
                    out.push(label);
                }
            }
            NodeItem::Dropdown(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Color(item) => {
                let hide_outer =
                    item.meta.layout == NodeFieldLayout::Embedded && !item.inline_panel;
                if let Some(label) = item.meta.shared_inline_label(hide_outer) {
                    out.push(label);
                }
            }
            NodeItem::Vector(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Segmented(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Range(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::FilePath(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Matrix(item) => {
                if let Some(label) = item.meta.shared_inline_label(false) {
                    out.push(label);
                }
            }
            NodeItem::Display(item) => {
                if item.visible
                    && item.show_label
                    && item.layout != NodeFieldLayout::Stacked
                    && let Some(label) = item.label.as_ref()
                    && !label.is_empty()
                {
                    out.push(label.clone());
                }
            }
            NodeItem::Section(item) => {
                if item.visible && (!item.show_header || !item.collapsed) {
                    for child in &item.items {
                        child.collect_inline_shared_labels(out);
                    }
                }
            }
            NodeItem::Button(_)
            | NodeItem::Preview(_)
            | NodeItem::Progress(_)
            | NodeItem::Status(_)
            | NodeItem::Row(_)
            | NodeItem::Divider(_)
            | NodeItem::Custom(_) => {}
        }
    }
}

macro_rules! impl_into_node_item {
    ($struct_ty:ty, $variant:ident) => {
        impl From<$struct_ty> for NodeItem {
            fn from(value: $struct_ty) -> Self {
                Self::$variant(value)
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Category 1: Core Inputs
// ---------------------------------------------------------------------------

/// 1. Action button sub-component (`Button` wrapper).
pub struct NodeButton {
    key: SharedString,
    label: SharedString,
    variant: ButtonVariant,
    danger: bool,
    icon: Option<SharedString>,
    icon_variant: IconVariant,
    icon_only: bool,
    size: ButtonSize,
    fill_width: bool,
    selected: bool,
    disabled: bool,
    visible: bool,
    tooltip: Option<SharedString>,
    tooltip_description: Option<SharedString>,
    on_click: Option<ActionCallback>,
}

impl NodeButton {
    pub fn new(key: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            variant: ButtonVariant::Secondary,
            danger: false,
            icon: None,
            icon_variant: IconVariant::Outline,
            icon_only: false,
            size: ButtonSize::Small,
            fill_width: true,
            selected: false,
            disabled: false,
            visible: true,
            tooltip: None,
            tooltip_description: None,
            on_click: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Primary)
    }

    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_variant(mut self, variant: IconVariant) -> Self {
        self.icon_variant = variant;
        self
    }

    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.icon_only = icon_only;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn fill_width(mut self, fill: bool) -> Self {
        self.fill_width = fill;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip = Some(title.into());
        self
    }

    pub fn tooltip_description(mut self, desc: impl Into<SharedString>) -> Self {
        self.tooltip_description = Some(desc.into());
        self
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let id = ctx.field_id(&self.key);
        let disabled = self.disabled || ctx.node_disabled;

        let mut btn = if self.icon_only
            && let Some(ic) = self.icon
        {
            Button::icon_square(ic)
                .icon_variant(self.icon_variant)
                .size(self.size)
        } else {
            let mut b = Button::new(self.label).size(self.size);
            if let Some(ic) = self.icon {
                b = b.icon(ic).icon_variant(self.icon_variant);
            }
            if self.fill_width {
                b = b.fill();
            }
            b
        };

        btn = btn
            .id(id)
            .variant(self.variant)
            .danger(self.danger)
            .selected(self.selected)
            .disabled(disabled)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if let Some(tip) = self.tooltip {
            btn = btn.tooltip(tip);
        }
        if let Some(desc) = self.tooltip_description {
            btn = btn.tooltip_shortcut(desc);
        }
        if !ctx.pass_through_clicks
            && let Some(cb) = self.on_click
        {
            btn = btn.on_click(move |w, cx| cb(w, cx));
        }

        Some(wrap_control_interaction(
            btn.into_any_element(),
            ctx.pass_through_clicks,
            false,
        ))
    }
}

impl_into_node_item!(NodeButton, Button);

/// 2. Integer numeric input sub-component (`NumberInput` in integer mode).
pub struct NodeInt {
    meta: FieldMeta,
    value: i32,
    range: RangeInclusive<i32>,
    default_value: Option<i32>,
    step: i32,
    unit: SharedString,
    show_steppers: bool,
    show_slider: bool,
    scrub_speed: f32,
    focus_handle: Option<FocusHandle>,
    on_change: Option<IntCallback>,
}

impl NodeInt {
    pub fn new(key: impl Into<SharedString>, value: i32, range: RangeInclusive<i32>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            value,
            range,
            default_value: None,
            step: 1,
            unit: "".into(),
            show_steppers: true,
            show_slider: false,
            scrub_speed: 1.0,
            focus_handle: None,
            on_change: None,
        }
    }

    pub fn default_value(mut self, default_value: i32) -> Self {
        self.default_value = Some(default_value);
        self
    }

    pub fn step(mut self, step: i32) -> Self {
        self.step = step.max(1);
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    pub fn show_slider(mut self, show: bool) -> Self {
        self.show_slider = show;
        self
    }

    pub fn scrub_speed(mut self, speed: f32) -> Self {
        self.scrub_speed = speed;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_change(mut self, cb: impl Fn(i32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;
        let f_range = (*self.range.start() as f32)..=(*self.range.end() as f32);

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && self.value != def)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def, w, cx)) as ActionCallback
                }))
        });

        let embedded = self.meta.layout == NodeFieldLayout::Embedded;
        let mut num = NumberInput::new(field_id.clone(), self.value as f32, f_range.clone())
            .fill_width()
            .compact()
            .integer()
            .step(self.step as f32)
            .scrub_speed(self.scrub_speed)
            .show_steppers(self.show_steppers)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if !self.unit.is_empty() {
            num = num.unit(self.unit.clone());
        }
        if embedded
            && self.meta.show_label
            && let Some(ref lbl) = self.meta.label
        {
            num = num.label(lbl.clone()).show_label(true);
        } else {
            num = num.show_label(false);
        }
        if let Some(ref tip) = self.meta.tooltip {
            num = num.tooltip(tip.clone());
        }
        if let Some(ref desc) = self.meta.tooltip_description {
            num = num.tooltip_description(desc.clone());
        }
        if let Some(handle) = self.focus_handle {
            num = num.focus_handle(handle);
        }
        if interactive && let Some(ref cb) = self.on_change {
            let cb_num = cb.clone();
            num = num.on_change(move |v, w, cx| cb_num(v.round() as i32, w, cx));
        }

        let control = if self.show_slider {
            let mut slider = Slider::new(
                SharedString::from(format!("{field_id}-slider")),
                self.value as f32,
                f_range,
            )
            .precision(0)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);
            if !self.unit.is_empty() {
                slider = slider.unit(self.unit);
            }
            if interactive && let Some(cb_sl) = self.on_change {
                slider = slider.on_change(move |v, w, cx| cb_sl(v.round() as i32, w, cx));
            }
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(ctx.theme.frame.medium.padding))
                .child(num)
                .child(slider)
                .into_any_element()
        } else {
            num.into_any_element()
        };

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            embedded,
            false,
            self.meta.tooltip.is_some(),
            true,
            reset_action,
            None,
            control,
        )
    }
}

impl_common_field_builders!(NodeInt);
impl_into_node_item!(NodeInt, Int);

/// 3. Floating-point numeric input sub-component (`NumberInput` and/or `Slider`).
pub struct NodeFloat {
    meta: FieldMeta,
    value: f32,
    range: RangeInclusive<f32>,
    default_value: Option<f32>,
    step: f32,
    precision: usize,
    unit: SharedString,
    presentation: NodeFloatPresentation,
    show_steppers: bool,
    compact_digits: Option<usize>,
    signed: bool,
    scrub_speed: f32,
    track_gradient: Option<Vec<Color>>,
    bipolar: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<FloatCallback>,
}

impl NodeFloat {
    pub fn new(key: impl Into<SharedString>, value: f32, range: RangeInclusive<f32>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            value,
            range,
            default_value: None,
            step: 0.1,
            precision: 2,
            unit: "".into(),
            presentation: NodeFloatPresentation::NumberField,
            show_steppers: true,
            compact_digits: None,
            signed: false,
            scrub_speed: 1.0,
            track_gradient: None,
            bipolar: false,
            focus_handle: None,
            on_change: None,
        }
    }

    pub fn default_value(mut self, default_value: f32) -> Self {
        self.default_value = Some(default_value);
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn presentation(mut self, presentation: NodeFloatPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    pub fn slider(mut self, enabled: bool) -> Self {
        self.presentation = if enabled {
            NodeFloatPresentation::SliderWithInput
        } else {
            NodeFloatPresentation::NumberField
        };
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    /// Sizes the number field to fit `digits` characters cleanly (like `ObjectBarNumber`).
    pub fn compact_digits(mut self, digits: usize) -> Self {
        self.compact_digits = Some(digits.max(1));
        self
    }

    pub fn signed(mut self, signed: bool) -> Self {
        self.signed = signed;
        self
    }

    pub fn scrub_speed(mut self, speed: f32) -> Self {
        self.scrub_speed = speed;
        self
    }

    pub fn track_gradient(mut self, stops: Vec<Color>) -> Self {
        self.track_gradient = if stops.len() >= 2 { Some(stops) } else { None };
        self
    }

    pub fn bipolar(mut self, enabled: bool) -> Self {
        self.bipolar = enabled;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_change(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    fn build_number_input(
        &self,
        id: SharedString,
        embedded_label: Option<SharedString>,
        tip_override: Option<(Option<SharedString>, Option<SharedString>)>,
        driven: bool,
        ctx: &NodeFieldContext<'_>,
    ) -> NumberInput {
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;
        let mut num = NumberInput::new(id, self.value, self.range.clone())
            .compact()
            .step(self.step)
            .precision(self.precision)
            .signed(self.signed)
            .scrub_speed(self.scrub_speed)
            .show_steppers(self.show_steppers)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if let Some(digits) = self.compact_digits {
            num = num.width(NumberInput::compact_digits_width(
                digits,
                ctx.theme,
                ctx.density,
            ));
        } else {
            num = num.fill_width();
        }

        if !self.unit.is_empty() {
            num = num.unit(self.unit.clone());
        }
        if let Some(lbl) = embedded_label {
            num = num.label(lbl).show_label(true);
        } else {
            num = num.show_label(false);
        }
        let (tip_title, tip_desc) = match tip_override {
            Some(pair) => pair,
            None => (
                self.meta.tooltip.clone(),
                self.meta.tooltip_description.clone(),
            ),
        };
        if let Some(tip) = tip_title {
            num = num.tooltip(tip);
        }
        if let Some(desc) = tip_desc {
            num = num.tooltip_description(desc);
        }
        if let Some(ref handle) = self.focus_handle {
            num = num.focus_handle(handle.clone());
        }
        if interactive && let Some(ref cb) = self.on_change {
            let cb_c = cb.clone();
            num = num.on_change(move |v, w, cx| cb_c(v, w, cx));
        }
        num
    }

    fn build_slider(
        &self,
        id: SharedString,
        disabled: bool,
        driven: bool,
        interactive: bool,
        ctx: &NodeFieldContext<'_>,
    ) -> Slider {
        let mut s = Slider::new(id, self.value, self.range.clone())
            .precision(self.precision)
            .bipolar(self.bipolar)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);
        if let Some(ref grad) = self.track_gradient {
            s = s.track_gradient(grad.clone());
        }
        if !self.unit.is_empty() {
            s = s.unit(self.unit.clone());
        }
        if interactive && let Some(ref cb) = self.on_change {
            let cb_c = cb.clone();
            s = s.on_change(move |v, w, cx| cb_c(v, w, cx));
        }
        s
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && (self.value - def).abs() > 1e-4)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def, w, cx)) as ActionCallback
                }))
        });

        let embedded = self.meta.layout == NodeFieldLayout::Embedded
            && self.presentation != NodeFloatPresentation::Slider;
        let embedded_label = if embedded && self.meta.show_label {
            self.meta.label.clone()
        } else {
            None
        };

        let compact_bare = self.compact_digits.is_some()
            && self.presentation == NodeFloatPresentation::NumberField
            && self.meta.layout != NodeFieldLayout::Stacked
            && !self.meta.show_label;

        if compact_bare {
            let tip_pair = effective_tooltip_pair(&self.meta, driven, driven_source.as_ref());
            let num = self
                .build_number_input(field_id.clone(), None, Some(tip_pair), driven, ctx)
                .into_any_element();
            let mut row = div()
                .id(SharedString::from(format!("{field_id}-compact")))
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ctx.theme.frame.gap(FrameTier::Small)))
                .when(!ctx.pass_through_clicks, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                })
                .child(num);
            if let Some(expose) = build_expose_button(ctx, &self.meta, &field_id) {
                row = row.child(div().flex_shrink_0().child(expose));
            }
            row = attach_field_context_menu(row, ctx, &self.meta, driven, true);
            return Some(row.into_any_element());
        }

        let control = match self.presentation {
            NodeFloatPresentation::NumberField => self
                .build_number_input(field_id, embedded_label, None, driven, ctx)
                .into_any_element(),
            NodeFloatPresentation::Slider => self
                .build_slider(field_id, disabled, driven, interactive, ctx)
                .into_any_element(),
            NodeFloatPresentation::SliderWithInput => {
                let num =
                    self.build_number_input(field_id.clone(), embedded_label, None, driven, ctx);
                let slider = self.build_slider(
                    SharedString::from(format!("{field_id}-slider")),
                    disabled,
                    driven,
                    interactive,
                    ctx,
                );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(ctx.theme.frame.medium.padding))
                    .child(num)
                    .child(slider)
                    .into_any_element()
            }
        };

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            embedded,
            false,
            self.meta.tooltip.is_some() && self.presentation != NodeFloatPresentation::Slider,
            true,
            reset_action,
            None,
            control,
        )
    }
}

impl_common_field_builders!(NodeFloat);
impl_into_node_item!(NodeFloat, Float);

/// 4. Single-line text string sub-component (`TextInput` wrapper).
pub struct NodeString {
    meta: FieldMeta,
    value: SharedString,
    default_value: Option<SharedString>,
    placeholder: SharedString,
    icon: Option<SharedString>,
    mono: bool,
    clearable: bool,
    select_all_on_focus: bool,
    invalid: bool,
    error_message: Option<SharedString>,
    max_len: Option<usize>,
    double_click_to_edit: bool,
    dimmed: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<TextCallback>,
    on_submit: Option<TextCallback>,
    on_blur: Option<TextCallback>,
    on_escape: Option<VoidCallback>,
}

impl NodeString {
    pub fn new(key: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            value: value.into(),
            default_value: None,
            placeholder: "Type here…".into(),
            icon: None,
            mono: false,
            clearable: false,
            select_all_on_focus: false,
            invalid: false,
            error_message: None,
            max_len: None,
            double_click_to_edit: false,
            dimmed: false,
            focus_handle: None,
            on_change: None,
            on_submit: None,
            on_blur: None,
            on_escape: None,
        }
    }

    pub fn default_value(mut self, default_value: impl Into<SharedString>) -> Self {
        self.default_value = Some(default_value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn select_all_on_focus(mut self, select: bool) -> Self {
        self.select_all_on_focus = select;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn error_message(mut self, message: impl Into<SharedString>) -> Self {
        self.error_message = Some(message.into());
        self
    }

    pub fn max_len(mut self, max_len: usize) -> Self {
        self.max_len = Some(max_len);
        self
    }

    /// Shows static text until double-clicked, then edits inline (`Enter`/blur commits, `Esc` cancels).
    pub fn double_click_to_edit(mut self, enabled: bool) -> Self {
        self.double_click_to_edit = enabled;
        self
    }

    /// Reduces text opacity (for hidden/inactive items) while preserving interaction.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_change(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_submit(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(cb));
        self
    }

    pub fn on_blur(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_blur = Some(Rc::new(cb));
        self
    }

    pub fn on_escape(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_escape = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && self.value != def)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.to_string(), w, cx))
                        as ActionCallback
                }))
        });

        let has_error = self.invalid || self.error_message.is_some();
        let control = if self.double_click_to_edit {
            InlineEditableString {
                id: field_id,
                value: self.value,
                placeholder: self.placeholder,
                mono: self.mono,
                dimmed: self.dimmed,
                disabled,
                driven,
                interactive,
                max_len: self.max_len,
                focus_handle: self.focus_handle,
                on_change: self.on_change,
                theme: ctx.theme.clone(),
                density: ctx.density,
            }
            .into_any_element()
        } else {
            let mut input = TextInput::new(field_id, self.value)
                .compact()
                .placeholder(self.placeholder)
                .clearable(self.clearable)
                .mono(self.mono)
                .select_all_on_focus(self.select_all_on_focus)
                .invalid(has_error)
                .disabled(disabled)
                .driven(driven)
                .theme(ctx.theme.clone())
                .density(ctx.density);

            if let Some(ic) = self.icon {
                input = input.icon(ic);
            }
            if let Some(handle) = self.focus_handle {
                input = input.focus_handle(handle);
            }
            if interactive {
                if let Some(cb) = self.on_change {
                    let max_len = self.max_len;
                    input = input.on_change(move |mut next, w, cx| {
                        if let Some(limit) = max_len
                            && next.chars().count() > limit
                        {
                            next = next.chars().take(limit).collect();
                        }
                        cb(next, w, cx);
                    });
                }
                if let Some(cb) = self.on_submit {
                    input = input.on_submit(move |s, w, cx| cb(s, w, cx));
                }
                if let Some(cb) = self.on_blur {
                    input = input.on_blur(move |s, w, cx| cb(s, w, cx));
                }
                if let Some(cb) = self.on_escape {
                    input = input.on_escape(move |w, cx| cb(w, cx));
                }
            }
            input.into_any_element()
        };

        let extra_note = self.error_message.map(|msg| (msg, ctx.theme.status.error));

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            extra_note,
            control,
        )
    }
}

struct InlineRenameState {
    editing: bool,
    pending_focus: bool,
    draft: String,
    focus: FocusHandle,
}

impl InlineRenameState {
    fn new(cx: &mut App) -> Self {
        Self {
            editing: false,
            pending_focus: false,
            draft: String::new(),
            focus: cx.focus_handle(),
        }
    }
}

#[derive(IntoElement)]
struct InlineEditableString {
    id: SharedString,
    value: SharedString,
    placeholder: SharedString,
    mono: bool,
    dimmed: bool,
    disabled: bool,
    driven: bool,
    interactive: bool,
    max_len: Option<usize>,
    focus_handle: Option<FocusHandle>,
    on_change: Option<TextCallback>,
    theme: Theme,
    density: Density,
}

impl RenderOnce for InlineEditableString {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            SharedString::from(format!("{}-inline-rename-state", self.id)),
            cx,
            |_, cx| InlineRenameState::new(cx),
        );

        let (editing, pending_focus, draft, state_focus) = {
            let st = state.read(cx);
            (
                st.editing,
                st.pending_focus,
                st.draft.clone(),
                st.focus.clone(),
            )
        };
        let focus = self.focus_handle.unwrap_or(state_focus);

        if !self.interactive && editing {
            state.update(cx, |st, _| {
                st.editing = false;
                st.pending_focus = false;
            });
        }

        if editing && self.interactive {
            if pending_focus {
                state.update(cx, |st, _| st.pending_focus = false);
                window.focus(&focus, cx);
            }
            let max_len = self.max_len;
            let st_change = state.clone();
            let st_submit = state.clone();
            let st_blur = state.clone();
            let st_esc = state.clone();
            let initial_submit = self.value.to_string();
            let initial_blur = initial_submit.clone();
            let cb_submit = self.on_change.clone();
            let cb_blur = self.on_change.clone();

            return TextInput::new(self.id, draft)
                .compact()
                .placeholder(self.placeholder)
                .mono(self.mono)
                .select_all_on_focus(true)
                .focus_handle(focus)
                .disabled(self.disabled)
                .driven(self.driven)
                .theme(self.theme)
                .density(self.density)
                .on_change(move |mut next, _, cx| {
                    if let Some(limit) = max_len
                        && next.chars().count() > limit
                    {
                        next = next.chars().take(limit).collect();
                    }
                    st_change.update(cx, |st, cx| {
                        st.draft = next;
                        cx.notify();
                    });
                })
                .on_submit(move |committed, w, cx| {
                    st_submit.update(cx, |st, cx| {
                        st.editing = false;
                        st.pending_focus = false;
                        cx.notify();
                    });
                    if committed != initial_submit
                        && let Some(ref cb) = cb_submit
                    {
                        cb(committed, w, cx);
                    }
                })
                .on_blur(move |committed, w, cx| {
                    st_blur.update(cx, |st, cx| {
                        st.editing = false;
                        st.pending_focus = false;
                        cx.notify();
                    });
                    if committed != initial_blur
                        && let Some(ref cb) = cb_blur
                    {
                        cb(committed, w, cx);
                    }
                })
                .on_escape(move |_, cx| {
                    st_esc.update(cx, |st, cx| {
                        st.editing = false;
                        st.pending_focus = false;
                        cx.notify();
                    });
                })
                .into_any_element();
        }

        let sizes = self.theme.control_sizes(self.density);
        let small_r = px(self.theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(self.theme.button_hover_bg());
        let is_empty = self.value.trim().is_empty();
        let display_text = if is_empty {
            self.placeholder
        } else {
            self.value.clone()
        };
        let text_color = if is_empty {
            self.theme.text.muted
        } else {
            self.theme.text.secondary
        };
        let mut label = Text::new(display_text)
            .xs()
            .semibold()
            .color(text_color)
            .truncate()
            .theme(self.theme.clone());
        if self.mono {
            label = label.mono();
        }

        let initial_value = self.value.to_string();
        let tt_theme = self.theme.clone();
        let density = self.density;

        div()
            .id(SharedString::from(format!("{}-lbl-edit", self.id)))
            .w_full()
            .min_w_0()
            .h(px(sizes.field_row))
            .px(px(sizes.inset_x_compact))
            .rounded(small_r)
            .flex()
            .flex_row()
            .items_center()
            .when(self.dimmed, |d| d.opacity(0.5))
            .when(self.interactive, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .tooltip(move |_, cx| {
                        Tooltip::new("Double-click to rename")
                            .theme(tt_theme.clone())
                            .density(density)
                            .into_view(cx)
                    })
                    .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            state.update(cx, |st, cx| {
                                st.editing = true;
                                st.pending_focus = true;
                                st.draft = initial_value.clone();
                                cx.notify();
                            });
                        }
                    })
            })
            .child(label)
            .into_any_element()
    }
}

impl_common_field_builders!(NodeString);
impl_into_node_item!(NodeString, String);

/// 5. Boolean sub-component (`Switch`, `Checkbox`, or `ToggleButton`).
pub struct NodeBool {
    meta: FieldMeta,
    value: bool,
    default_value: Option<bool>,
    style: NodeBoolStyle,
    indeterminate: bool,
    icon: Option<SharedString>,
    on_label: Option<SharedString>,
    off_label: Option<SharedString>,
    on_change: Option<BoolCallback>,
}

impl NodeBool {
    pub fn new(key: impl Into<SharedString>, value: bool) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            value,
            default_value: None,
            style: NodeBoolStyle::Switch,
            indeterminate: false,
            icon: None,
            on_label: None,
            off_label: None,
            on_change: None,
        }
    }

    pub fn default_value(mut self, default_value: bool) -> Self {
        self.default_value = Some(default_value);
        self
    }

    pub fn style(mut self, style: NodeBoolStyle) -> Self {
        self.style = style;
        self
    }

    pub fn switch(self) -> Self {
        self.style(NodeBoolStyle::Switch)
    }

    pub fn checkbox(self) -> Self {
        self.style(NodeBoolStyle::Checkbox)
    }

    pub fn toggle_button(self) -> Self {
        self.style(NodeBoolStyle::ToggleButton)
    }

    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn on_label(mut self, label: impl Into<SharedString>) -> Self {
        self.on_label = Some(label.into());
        self
    }

    pub fn off_label(mut self, label: impl Into<SharedString>) -> Self {
        self.off_label = Some(label.into());
        self
    }

    pub fn on_change(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle(self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change(cb)
    }

    fn state_text(&self) -> Option<SharedString> {
        if self.value {
            self.on_label.clone()
        } else {
            self.off_label.clone()
        }
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && self.value != def)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def, w, cx)) as ActionCallback
                }))
        });

        let state_txt = self.state_text();
        let next_val = !self.value;
        let mut right_align_inline = false;
        let mut suppress_outer_label = false;

        let control = match self.style {
            NodeBoolStyle::Switch => {
                right_align_inline = self.meta.layout != NodeFieldLayout::Stacked;
                let mut sw = Switch::new(field_id, self.value)
                    .disabled(disabled)
                    .driven(driven)
                    .theme(ctx.theme.clone())
                    .density(ctx.density);
                if let Some(txt) = state_txt {
                    sw = sw.label(txt);
                }
                if interactive && let Some(cb) = self.on_change {
                    sw = sw.on_toggle(move |v, w, cx| cb(v, w, cx));
                }
                sw.into_any_element()
            }
            NodeBoolStyle::Checkbox => {
                right_align_inline = self.meta.layout != NodeFieldLayout::Stacked;
                let mut ck = Checkbox::new(field_id, self.value)
                    .indeterminate(self.indeterminate)
                    .disabled(disabled)
                    .driven(driven)
                    .theme(ctx.theme.clone())
                    .density(ctx.density);
                if let Some(txt) = state_txt {
                    ck = ck.label(txt);
                }
                if interactive && let Some(cb) = self.on_change {
                    ck = ck.on_toggle(move |v, w, cx| cb(v, w, cx));
                }
                ck.into_any_element()
            }
            NodeBoolStyle::ToggleButton => {
                let btn_label = if let Some(txt) = state_txt {
                    txt
                } else {
                    suppress_outer_label = self.meta.layout == NodeFieldLayout::Embedded;
                    if suppress_outer_label {
                        self.meta
                            .label
                            .clone()
                            .unwrap_or_else(|| if self.value { "On" } else { "Off" }.into())
                    } else {
                        if self.value { "True" } else { "False" }.into()
                    }
                };
                let mut btn = Button::new(btn_label)
                    .id(field_id)
                    .small()
                    .fill()
                    .selected(self.value)
                    .disabled(disabled)
                    .driven(driven)
                    .theme(ctx.theme.clone())
                    .density(ctx.density);
                if let Some(ic) = self.icon {
                    btn = btn.icon(ic);
                }
                if interactive && let Some(cb) = self.on_change {
                    btn = btn.on_click(move |w, cx| cb(next_val, w, cx));
                }
                btn.into_any_element()
            }
        };

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            suppress_outer_label,
            right_align_inline,
            false,
            true,
            reset_action,
            None,
            control,
        )
    }
}

impl_common_field_builders!(NodeBool);
impl_into_node_item!(NodeBool, Bool);

/// 6. Dropdown selection sub-component (`Dropdown` wrapper).
pub struct NodeDropdown {
    meta: FieldMeta,
    items: Vec<DropdownItem>,
    selected: Option<SharedString>,
    default_value: Option<SharedString>,
    placeholder: SharedString,
    icon: Option<SharedString>,
    searchable: bool,
    search_placeholder: SharedString,
    clearable: bool,
    open: Option<bool>,
    menu_width: Option<Pixels>,
    max_menu_height: Option<Pixels>,
    invalid: bool,
    focus_handle: Option<FocusHandle>,
    on_select: Option<SharedCallback>,
    on_clear: Option<VoidCallback>,
    on_open_change: Option<BoolCallback>,
}

impl NodeDropdown {
    pub fn new(
        key: impl Into<SharedString>,
        items: Vec<DropdownItem>,
        selected: Option<SharedString>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            items,
            selected,
            default_value: None,
            placeholder: "Select…".into(),
            icon: None,
            searchable: false,
            search_placeholder: "Search…".into(),
            clearable: false,
            open: None,
            menu_width: None,
            max_menu_height: None,
            invalid: false,
            focus_handle: None,
            on_select: None,
            on_clear: None,
            on_open_change: None,
        }
    }

    pub fn from_options(
        key: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected: Option<SharedString>,
    ) -> Self {
        Self::new(
            key,
            options.into_iter().map(DropdownItem::Option).collect(),
            selected,
        )
    }

    pub fn default_value(mut self, default_value: impl Into<SharedString>) -> Self {
        self.default_value = Some(default_value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.search_placeholder = placeholder.into();
        self
    }

    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn menu_width(mut self, width: Pixels) -> Self {
        self.menu_width = Some(width);
        self
    }

    pub fn max_menu_height(mut self, height: Pixels) -> Self {
        self.max_menu_height = Some(height);
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    pub fn on_clear(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(cb));
        self
    }

    pub fn on_open_change(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            let differs = self.selected.as_ref() != Some(&def);
            (interactive && differs)
                .then_some(())
                .and(self.on_select.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.clone(), w, cx))
                        as ActionCallback
                }))
        });

        let mut dd = Dropdown::from_items(field_id, self.items, self.selected)
            .compact()
            .fill_width()
            .placeholder(self.placeholder)
            .searchable(self.searchable)
            .search_placeholder(self.search_placeholder)
            .clearable(self.clearable)
            .invalid(self.invalid)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if let Some(ic) = self.icon {
            dd = dd.icon(ic);
        }
        if let Some(open) = self.open {
            dd = dd.open(open);
        }
        if let Some(mw) = self.menu_width {
            dd = dd.menu_width(mw);
        }
        if let Some(mh) = self.max_menu_height {
            dd = dd.max_menu_height(mh);
        }
        if let Some(handle) = self.focus_handle {
            dd = dd.focus_handle(handle);
        }
        if interactive {
            if let Some(cb) = self.on_select {
                dd = dd.on_select(move |v, w, cx| cb(v, w, cx));
            }
            if let Some(cb) = self.on_clear {
                dd = dd.on_clear(move |w, cx| cb(w, cx));
            }
            if let Some(cb) = self.on_open_change {
                dd = dd.on_open_change(move |open, w, cx| cb(open, w, cx));
            }
        }

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            dd.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeDropdown);
impl_into_node_item!(NodeDropdown, Dropdown);

/// 7. Color & gradient sub-component (`ColorPicker` wrapper).
pub struct NodeColor {
    meta: FieldMeta,
    fill: ColorFill,
    default_value: Option<ColorFill>,
    allow_gradient: bool,
    show_hex: bool,
    open: Option<bool>,
    inline_panel: bool,
    custom_colors: Vec<Color>,
    custom_gradients: Vec<LinearGradient>,
    on_change: Option<ColorCallback>,
    on_fill_change: Option<FillCallback>,
    on_add_color: Option<ColorCallback>,
    on_remove_color: Option<ColorCallback>,
    on_add_gradient: Option<GradientCallback>,
    on_remove_gradient: Option<GradientCallback>,
    on_toggle_open: Option<ActionCallback>,
    on_close: Option<ActionCallback>,
    on_eyedropper: Option<ActionCallback>,
    on_copy: Option<SharedCallback>,
}

impl NodeColor {
    pub fn new(key: impl Into<SharedString>, color: Color) -> Self {
        Self::fill(key, ColorFill::Solid(color)).allow_gradient(false)
    }

    pub fn fill(key: impl Into<SharedString>, fill: impl Into<ColorFill>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Inline),
            fill: fill.into(),
            default_value: None,
            allow_gradient: true,
            show_hex: true,
            open: None,
            inline_panel: false,
            custom_colors: Vec::new(),
            custom_gradients: Vec::new(),
            on_change: None,
            on_fill_change: None,
            on_add_color: None,
            on_remove_color: None,
            on_add_gradient: None,
            on_remove_gradient: None,
            on_toggle_open: None,
            on_close: None,
            on_eyedropper: None,
            on_copy: None,
        }
    }

    pub fn default_value(mut self, default_value: impl Into<ColorFill>) -> Self {
        self.default_value = Some(default_value.into());
        self
    }

    pub fn allow_gradient(mut self, allow: bool) -> Self {
        self.allow_gradient = allow;
        self
    }

    pub fn show_hex(mut self, show: bool) -> Self {
        self.show_hex = show;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn inline_panel(mut self, inline: bool) -> Self {
        self.inline_panel = inline;
        self
    }

    pub fn custom_colors(mut self, colors: Vec<Color>) -> Self {
        self.custom_colors = colors;
        self
    }

    pub fn custom_gradients(mut self, gradients: Vec<LinearGradient>) -> Self {
        self.custom_gradients = gradients;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_fill_change(
        mut self,
        cb: impl Fn(ColorFill, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_fill_change = Some(Rc::new(cb));
        self
    }

    pub fn on_add_color(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_add_color = Some(Rc::new(cb));
        self
    }

    pub fn on_remove_color(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove_color = Some(Rc::new(cb));
        self
    }

    pub fn on_add_gradient(
        mut self,
        cb: impl Fn(LinearGradient, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add_gradient = Some(Rc::new(cb));
        self
    }

    pub fn on_remove_gradient(
        mut self,
        cb: impl Fn(LinearGradient, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_gradient = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_open(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_open = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    pub fn on_eyedropper(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_eyedropper = Some(Rc::new(cb));
        self
    }

    pub fn on_copy(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            if !interactive || def == self.fill {
                return None;
            }
            if let Some(cb) = self.on_fill_change.clone() {
                Some(
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.clone(), w, cx))
                        as ActionCallback,
                )
            } else {
                self.on_change.clone().map(|cb| {
                    let c = def.primary_color();
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(c, w, cx)) as ActionCallback
                })
            }
        });

        let embedded = self.meta.layout == NodeFieldLayout::Embedded && !self.inline_panel;
        let mut picker = if self.allow_gradient || self.fill.is_gradient() {
            ColorPicker::fill(field_id, self.fill.clone())
        } else {
            ColorPicker::new(field_id, self.fill.primary_color())
        }
        .compact()
        .allow_gradient(self.allow_gradient)
        .show_hex(self.show_hex)
        .inline_panel(self.inline_panel)
        .disabled(disabled)
        .driven(driven)
        .custom_colors(self.custom_colors)
        .custom_gradients(self.custom_gradients)
        .theme(ctx.theme.clone())
        .panel_theme(ctx.popover_theme.clone())
        .density(ctx.density);

        if let Some(open) = self.open {
            picker = picker.open(open);
        }

        if embedded
            && self.meta.show_label
            && let Some(ref lbl) = self.meta.label
        {
            picker = picker.label(lbl.clone());
        }

        if interactive {
            if let Some(cb) = self.on_change.clone() {
                let cb_c = cb.clone();
                picker = picker.on_change(move |c, w, cx| cb_c(c, w, cx));
                if self.on_fill_change.is_none() && (self.allow_gradient || self.fill.is_gradient())
                {
                    picker = picker.on_fill_change(move |f, w, cx| cb(f.primary_color(), w, cx));
                }
            }
            if let Some(cb) = self.on_fill_change {
                picker = picker.on_fill_change(move |f, w, cx| cb(f, w, cx));
            }
            if let Some(cb) = self.on_add_color {
                picker = picker.on_add_color(move |c, w, cx| cb(c, w, cx));
            }
            if let Some(cb) = self.on_remove_color {
                picker = picker.on_remove_color(move |c, w, cx| cb(c, w, cx));
            }
            if let Some(cb) = self.on_add_gradient {
                picker = picker.on_add_gradient(move |g, w, cx| cb(g, w, cx));
            }
            if let Some(cb) = self.on_remove_gradient {
                picker = picker.on_remove_gradient(move |g, w, cx| cb(g, w, cx));
            }
            if let Some(cb) = self.on_toggle_open {
                picker = picker.on_toggle_open(move |w, cx| cb(w, cx));
            }
            if let Some(cb) = self.on_close {
                picker = picker.on_close(move |w, cx| cb(w, cx));
            }
            if let Some(cb) = self.on_eyedropper {
                picker = picker.on_eyedropper(move |w, cx| cb(w, cx));
            }
            if let Some(cb) = self.on_copy {
                picker = picker.on_copy(move |s, w, cx| cb(s, w, cx));
            }
        }

        let right_align_inline = self.meta.layout == NodeFieldLayout::Inline && !self.inline_panel;
        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            embedded,
            right_align_inline,
            false,
            true,
            reset_action,
            None,
            picker.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeColor);
impl_into_node_item!(NodeColor, Color);

/// 8. Multi-axis vector sub-component (`VectorInput` wrapper for `vec2`/`vec3`/`vec4`/`ivec2`).
pub struct NodeVector {
    meta: FieldMeta,
    values: Vec<f32>,
    default_value: Option<Vec<f32>>,
    range: RangeInclusive<f32>,
    axes: Vec<SharedString>,
    show_axis_colors: bool,
    axis_colors: Vec<Color>,
    step: f32,
    precision: usize,
    allow_decimal: bool,
    unit: SharedString,
    orientation: VectorOrientation,
    linkable: bool,
    linked: bool,
    show_steppers: bool,
    on_change: Option<VecFloatCallback>,
    on_toggle_link: Option<BoolCallback>,
}

impl NodeVector {
    pub fn vec2(
        key: impl Into<SharedString>,
        values: [f32; 2],
        range: RangeInclusive<f32>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            values: values.to_vec(),
            default_value: None,
            range,
            axes: vec!["X".into(), "Y".into()],
            show_axis_colors: false,
            axis_colors: Vec::new(),
            step: 0.5,
            precision: 1,
            allow_decimal: true,
            unit: "".into(),
            orientation: VectorOrientation::Horizontal,
            linkable: false,
            linked: false,
            show_steppers: false,
            on_change: None,
            on_toggle_link: None,
        }
    }

    pub fn vec3(
        key: impl Into<SharedString>,
        values: [f32; 3],
        range: RangeInclusive<f32>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            values: values.to_vec(),
            default_value: None,
            range,
            axes: vec!["X".into(), "Y".into(), "Z".into()],
            show_axis_colors: false,
            axis_colors: Vec::new(),
            step: 0.5,
            precision: 1,
            allow_decimal: true,
            unit: "".into(),
            orientation: VectorOrientation::Horizontal,
            linkable: false,
            linked: false,
            show_steppers: false,
            on_change: None,
            on_toggle_link: None,
        }
    }

    pub fn vec4(
        key: impl Into<SharedString>,
        values: [f32; 4],
        range: RangeInclusive<f32>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            values: values.to_vec(),
            default_value: None,
            range,
            axes: vec!["X".into(), "Y".into(), "Z".into(), "W".into()],
            show_axis_colors: false,
            axis_colors: Vec::new(),
            step: 0.5,
            precision: 1,
            allow_decimal: true,
            unit: "".into(),
            orientation: VectorOrientation::Vertical,
            linkable: false,
            linked: false,
            show_steppers: false,
            on_change: None,
            on_toggle_link: None,
        }
    }

    pub fn ivec2(
        key: impl Into<SharedString>,
        values: [i32; 2],
        range: RangeInclusive<i32>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            values: vec![values[0] as f32, values[1] as f32],
            default_value: None,
            range: (*range.start() as f32)..=(*range.end() as f32),
            axes: vec!["X".into(), "Y".into()],
            show_axis_colors: false,
            axis_colors: Vec::new(),
            step: 1.0,
            precision: 0,
            allow_decimal: false,
            unit: "".into(),
            orientation: VectorOrientation::Horizontal,
            linkable: false,
            linked: false,
            show_steppers: false,
            on_change: None,
            on_toggle_link: None,
        }
    }

    pub fn default_value(mut self, values: impl IntoIterator<Item = f32>) -> Self {
        self.default_value = Some(values.into_iter().collect());
        self
    }

    pub fn axes<I>(mut self, axes: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<SharedString>,
    {
        self.axes = axes.into_iter().map(Into::into).collect();
        self
    }

    /// Shows or hides per-axis indicator color bars (`theme.vector` unless `axis_colors` overrides).
    pub fn show_axis_colors(mut self, show: bool) -> Self {
        self.show_axis_colors = show;
        self
    }

    pub fn axis_colors(mut self, colors: Vec<Color>) -> Self {
        self.show_axis_colors = !colors.is_empty();
        self.axis_colors = colors;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn orientation(mut self, orientation: VectorOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn horizontal(self) -> Self {
        self.orientation(VectorOrientation::Horizontal)
    }

    pub fn vertical(self) -> Self {
        self.orientation(VectorOrientation::Vertical)
    }

    pub fn linkable(mut self, linkable: bool) -> Self {
        self.linkable = linkable;
        self
    }

    pub fn linked(mut self, linked: bool) -> Self {
        self.linked = linked;
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(Vec<f32>, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_change_vec2(self, cb: impl Fn([f32; 2], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 2 {
                cb([vals[0], vals[1]], w, cx);
            }
        })
    }

    pub fn on_change_vec3(self, cb: impl Fn([f32; 3], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 3 {
                cb([vals[0], vals[1], vals[2]], w, cx);
            }
        })
    }

    pub fn on_change_vec4(self, cb: impl Fn([f32; 4], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 4 {
                cb([vals[0], vals[1], vals[2], vals[3]], w, cx);
            }
        })
    }

    pub fn on_change_ivec2(self, cb: impl Fn([i32; 2], &mut Window, &mut App) + 'static) -> Self {
        self.on_change(move |vals, w, cx| {
            if vals.len() >= 2 {
                cb([vals[0].round() as i32, vals[1].round() as i32], w, cx);
            }
        })
    }

    pub fn on_toggle_link(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_link = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            let differs = self.values.len() == def.len()
                && self
                    .values
                    .iter()
                    .zip(def.iter())
                    .any(|(a, b)| (a - b).abs() > 1e-4);
            (interactive && differs)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.clone(), w, cx))
                        as ActionCallback
                }))
        });

        let mut vec_in = VectorInput::new(field_id, self.values, self.range)
            .compact()
            .fill_width()
            .axes(self.axes)
            .step(self.step)
            .precision(self.precision)
            .allow_decimal(self.allow_decimal)
            .orientation(self.orientation)
            .linkable(self.linkable)
            .linked(self.linked)
            .show_steppers(self.show_steppers)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if !self.axis_colors.is_empty() {
            vec_in = vec_in.axis_colors(self.axis_colors);
        }
        vec_in = vec_in.show_axis_colors(self.show_axis_colors);

        if !self.unit.is_empty() {
            vec_in = vec_in.unit(self.unit);
        }
        if interactive {
            if let Some(cb) = self.on_change {
                vec_in = vec_in.on_change(move |v, w, cx| cb(v, w, cx));
            }
            if let Some(cb) = self.on_toggle_link {
                vec_in = vec_in.on_toggle_link(move |l, w, cx| cb(l, w, cx));
            }
        }

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            vec_in.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeVector);
impl_into_node_item!(NodeVector, Vector);

/// 9. Segmented radio-group sub-component (`SegmentedControl` wrapper).
pub struct NodeSegmented {
    meta: FieldMeta,
    options: Vec<SegmentedOption>,
    selected: usize,
    default_value: Option<usize>,
    orientation: SegmentedOrientation,
    fill: bool,
    on_select: Option<IndexCallback>,
}

impl NodeSegmented {
    pub fn new(
        key: impl Into<SharedString>,
        options: Vec<SegmentedOption>,
        selected: usize,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            options,
            selected,
            default_value: None,
            orientation: SegmentedOrientation::Horizontal,
            fill: true,
            on_select: None,
        }
    }

    pub fn default_value(mut self, default_value: usize) -> Self {
        self.default_value = Some(default_value);
        self
    }

    pub fn orientation(mut self, orientation: SegmentedOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    pub fn vertical(self) -> Self {
        self.orientation(SegmentedOrientation::Vertical)
    }

    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    pub fn on_select(mut self, cb: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && self.selected != def)
                .then_some(())
                .and(self.on_select.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def, w, cx)) as ActionCallback
                }))
        });

        let mut seg = SegmentedControl::new(field_id, self.options, self.selected)
            .orientation(self.orientation)
            .fill(self.fill)
            .disabled(disabled || driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if interactive && let Some(cb) = self.on_select {
            seg = seg.on_select(move |ix, w, cx| cb(ix, w, cx));
        }

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            seg.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeSegmented);
impl_into_node_item!(NodeSegmented, Segmented);

// ---------------------------------------------------------------------------
// Category 2: Extended Data & Media Inputs
// ---------------------------------------------------------------------------

/// 10. Min/Max range pair sub-component (`NumberInput` pair + active interval bar).
pub struct NodeRange {
    meta: FieldMeta,
    value: (f32, f32),
    bounds: RangeInclusive<f32>,
    default_value: Option<(f32, f32)>,
    min_label: SharedString,
    max_label: SharedString,
    step: f32,
    precision: usize,
    unit: SharedString,
    min_gap: f32,
    show_steppers: bool,
    on_change: Option<RangeCallback>,
}

impl NodeRange {
    pub fn new(
        key: impl Into<SharedString>,
        value: (f32, f32),
        bounds: RangeInclusive<f32>,
    ) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            value,
            bounds,
            default_value: None,
            min_label: "Min".into(),
            max_label: "Max".into(),
            step: 0.1,
            precision: 2,
            unit: "".into(),
            min_gap: 0.0,
            show_steppers: false,
            on_change: None,
        }
    }

    pub fn default_value(mut self, default_value: (f32, f32)) -> Self {
        self.default_value = Some(default_value);
        self
    }

    pub fn min_label(mut self, label: impl Into<SharedString>) -> Self {
        self.min_label = label.into();
        self
    }

    pub fn max_label(mut self, label: impl Into<SharedString>) -> Self {
        self.max_label = label.into();
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn min_gap(mut self, gap: f32) -> Self {
        self.min_gap = gap.max(0.0);
        self
    }

    pub fn show_steppers(mut self, show: bool) -> Self {
        self.show_steppers = show;
        self
    }

    pub fn on_change(mut self, cb: impl Fn((f32, f32), &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;
        let theme = ctx.theme;
        let sizes = theme.control_sizes(ctx.density);
        let lo = *self.bounds.start();
        let hi = *self.bounds.end();
        let span = (hi - lo).abs().max(f32::EPSILON);
        let cur_min = self.value.0.clamp(lo, hi);
        let cur_max = self.value.1.clamp(cur_min, hi);
        let t_min = ((cur_min - lo) / span).clamp(0.0, 1.0);
        let t_max = ((cur_max - lo) / span).clamp(t_min, 1.0);

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            let differs = (cur_min - def.0).abs() > 1e-4 || (cur_max - def.1).abs() > 1e-4;
            (interactive && differs)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def, w, cx)) as ActionCallback
                }))
        });

        let bar_color = if driven {
            theme.node.driven_fg
        } else {
            theme.slider.active_bg
        };
        let radius = px(theme.frame.radius_min);
        let bar = div()
            .relative()
            .w_full()
            .h(px(sizes.slider_rail))
            .rounded(radius)
            .bg(to_hsla(theme.scrollbar.track))
            .border_1()
            .border_color(to_hsla(theme.border))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(t_min))
                    .w(relative((t_max - t_min).max(0.02)))
                    .rounded(radius)
                    .bg(to_hsla(bar_color)),
            );

        let mut min_in = NumberInput::new(
            SharedString::from(format!("{field_id}-min")),
            cur_min,
            self.bounds.clone(),
        )
        .fill_width()
        .compact()
        .label(self.min_label)
        .step(self.step)
        .precision(self.precision)
        .show_steppers(self.show_steppers)
        .disabled(disabled)
        .driven(driven)
        .theme(theme.clone())
        .density(ctx.density);

        let mut max_in = NumberInput::new(
            SharedString::from(format!("{field_id}-max")),
            cur_max,
            self.bounds.clone(),
        )
        .fill_width()
        .compact()
        .label(self.max_label)
        .step(self.step)
        .precision(self.precision)
        .show_steppers(self.show_steppers)
        .disabled(disabled)
        .driven(driven)
        .theme(theme.clone())
        .density(ctx.density);

        if !self.unit.is_empty() {
            min_in = min_in.unit(self.unit.clone());
            max_in = max_in.unit(self.unit.clone());
        }
        if interactive && let Some(cb) = self.on_change {
            let b_min = self.bounds.clone();
            let gap_min = self.min_gap;
            let cb_min = cb.clone();
            min_in = min_in.on_change(move |v, w, cx| {
                cb_min(clamp_range_min(v, cur_max, &b_min, gap_min), w, cx);
            });

            let b_max = self.bounds;
            let gap_max = self.min_gap;
            max_in = max_in.on_change(move |v, w, cx| {
                cb(clamp_range_max(cur_min, v, &b_max, gap_max), w, cx);
            });
        }

        let inputs_row = Row::new()
            .gap_small()
            .fill()
            .theme(theme.clone())
            .child(div().flex_1().min_w_0().child(min_in))
            .child(div().flex_1().min_w_0().child(max_in));

        let control = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme.frame.medium.padding))
            .child(bar)
            .child(inputs_row)
            .into_any_element();

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            control,
        )
    }
}

impl_common_field_builders!(NodeRange);
impl_into_node_item!(NodeRange, Range);

/// 11. File path input sub-component (`TextInput` + browse & reload buttons).
pub struct NodeFilePath {
    meta: FieldMeta,
    path: SharedString,
    default_value: Option<SharedString>,
    placeholder: SharedString,
    filters: Vec<NodeFileFilter>,
    show_browse: bool,
    show_reload: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<TextCallback>,
    on_browse: Option<ActionCallback>,
    on_reload: Option<ActionCallback>,
}

impl NodeFilePath {
    pub fn new(key: impl Into<SharedString>, path: impl Into<SharedString>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            path: path.into(),
            default_value: None,
            placeholder: "Choose file…".into(),
            filters: Vec::new(),
            show_browse: true,
            show_reload: true,
            focus_handle: None,
            on_change: None,
            on_browse: None,
            on_reload: None,
        }
    }

    pub fn default_value(mut self, default_value: impl Into<SharedString>) -> Self {
        self.default_value = Some(default_value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn filters(mut self, filters: Vec<NodeFileFilter>) -> Self {
        self.filters = filters;
        self
    }

    pub fn show_browse(mut self, show: bool) -> Self {
        self.show_browse = show;
        self
    }

    pub fn show_reload(mut self, show: bool) -> Self {
        self.show_reload = show;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_change(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    pub fn on_browse(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_browse = Some(Rc::new(cb));
        self
    }

    pub fn on_reload(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_reload = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|def| {
            (interactive && self.path != def)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.to_string(), w, cx))
                        as ActionCallback
                }))
        });

        let mut input = TextInput::new(field_id.clone(), self.path)
            .compact()
            .mono(true)
            .placeholder(self.placeholder)
            .disabled(disabled)
            .driven(driven)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if let Some(handle) = self.focus_handle {
            input = input.focus_handle(handle);
        }
        if interactive && let Some(cb) = self.on_change {
            input = input.on_change(move |s, w, cx| cb(s, w, cx));
        }

        let mut row = Row::new()
            .gap_small()
            .fill()
            .theme(ctx.theme.clone())
            .child(div().flex_1().min_w_0().child(input));

        if self.show_browse {
            let mut browse_btn = Button::icon_square("folder-open")
                .id(SharedString::from(format!("{field_id}-browse")))
                .small()
                .disabled(disabled || driven)
                .tooltip("Browse file")
                .theme(ctx.theme.clone())
                .density(ctx.density);

            if !self.filters.is_empty() {
                let exts: Vec<String> = self
                    .filters
                    .iter()
                    .flat_map(|f| f.extensions.iter().map(|e| format!(".{e}")))
                    .collect();
                if !exts.is_empty() {
                    browse_btn = browse_btn.tooltip_shortcut(exts.join(", "));
                }
            }
            if interactive && let Some(cb) = self.on_browse {
                browse_btn = browse_btn.on_click(move |w, cx| cb(w, cx));
            }
            row = row.child(div().flex_shrink_0().child(browse_btn));
        }

        if self.show_reload {
            let mut reload_btn = Button::icon_square("refresh")
                .id(SharedString::from(format!("{field_id}-reload")))
                .small()
                .disabled(disabled || driven)
                .tooltip("Reload file")
                .theme(ctx.theme.clone())
                .density(ctx.density);
            if interactive && let Some(cb) = self.on_reload {
                reload_btn = reload_btn.on_click(move |w, cx| cb(w, cx));
            }
            row = row.child(div().flex_shrink_0().child(reload_btn));
        }

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            row.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeFilePath);
impl_into_node_item!(NodeFilePath, FilePath);

/// 12. Numeric matrix grid sub-component (`rows × cols` `NumberInput`s).
pub struct NodeMatrix {
    meta: FieldMeta,
    rows: usize,
    cols: usize,
    values: Vec<f32>,
    default_value: Option<Vec<f32>>,
    range: RangeInclusive<f32>,
    step: f32,
    precision: usize,
    on_change: Option<VecFloatCallback>,
}

impl NodeMatrix {
    pub fn new(key: impl Into<SharedString>, rows: usize, cols: usize, values: Vec<f32>) -> Self {
        Self {
            meta: FieldMeta::new(key, NodeFieldLayout::Stacked),
            rows: rows.max(1),
            cols: cols.max(1),
            values,
            default_value: None,
            range: -100.0..=100.0,
            step: 0.1,
            precision: 2,
            on_change: None,
        }
    }

    pub fn default_value(mut self, values: impl IntoIterator<Item = f32>) -> Self {
        self.default_value = Some(values.into_iter().collect());
        self
    }

    pub fn range(mut self, range: RangeInclusive<f32>) -> Self {
        self.range = range;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = decimals;
        self
    }

    pub fn on_change(mut self, cb: impl Fn(Vec<f32>, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.meta.visible {
            return None;
        }
        let field_id = ctx.field_id(self.meta.state_key());
        let (driven, driven_source) = ctx.resolve_driven(
            self.meta.socket_key.as_ref(),
            self.meta.driven,
            self.meta.driven_by.as_ref(),
        );
        let disabled = self.meta.disabled || ctx.node_disabled;
        let interactive = !disabled && !driven && !ctx.pass_through_clicks;
        let total = self.rows * self.cols;
        let mut padded = self.values;
        padded.resize(total, 0.0);

        let reset_action: Option<ActionCallback> = self.default_value.and_then(|mut def| {
            def.resize(total, 0.0);
            let differs = padded
                .iter()
                .zip(def.iter())
                .any(|(a, b)| (a - b).abs() > 1e-4);
            (interactive && differs)
                .then_some(())
                .and(self.on_change.clone().map(|cb| {
                    Rc::new(move |w: &mut Window, cx: &mut App| cb(def.clone(), w, cx))
                        as ActionCallback
                }))
        });

        let gap = ctx.theme.frame.gap(FrameTier::Small);
        let snapshot = Rc::new(padded);
        let mut grid = div().w_full().flex().flex_col().gap(px(gap));

        for r in 0..self.rows {
            let mut row_el = div().w_full().flex().flex_row().items_center().gap(px(gap));
            for c in 0..self.cols {
                let ix = r * self.cols + c;
                let cell_id = SharedString::from(format!("{field_id}-r{r}c{c}"));
                let mut cell = NumberInput::new(cell_id, snapshot[ix], self.range.clone())
                    .fill_width()
                    .compact()
                    .show_steppers(false)
                    .step(self.step)
                    .precision(self.precision)
                    .disabled(disabled)
                    .driven(driven)
                    .theme(ctx.theme.clone())
                    .density(ctx.density);

                if interactive && let Some(ref cb) = self.on_change {
                    let cb_c = cb.clone();
                    let snap_c = snapshot.clone();
                    cell = cell.on_change(move |v, w, cx| {
                        let mut next = (*snap_c).clone();
                        next[ix] = v;
                        cb_c(next, w, cx);
                    });
                }
                row_el = row_el.child(div().flex_1().min_w_0().child(cell));
            }
            grid = grid.child(row_el);
        }

        render_field_shell(
            ctx,
            &self.meta,
            driven,
            driven_source,
            false,
            false,
            false,
            true,
            reset_action,
            None,
            grid.into_any_element(),
        )
    }
}

impl_common_field_builders!(NodeMatrix);
impl_into_node_item!(NodeMatrix, Matrix);

// ---------------------------------------------------------------------------
// Category 3: Display, Preview & Feedback
// ---------------------------------------------------------------------------

const COPIED_FEEDBACK_DURATION: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct DisplayCopyState {
    copied_at: Option<Instant>,
}

impl DisplayCopyState {
    fn is_copied(&self) -> bool {
        self.copied_at
            .is_some_and(|t| t.elapsed() < COPIED_FEEDBACK_DURATION)
    }

    fn mark_copied(&mut self) {
        self.copied_at = Some(Instant::now());
    }
}

#[derive(IntoElement)]
struct DisplayCopyButton {
    id: SharedString,
    value: SharedString,
    disabled: bool,
    pass_through: bool,
    on_copy: Option<SharedCallback>,
    theme: Theme,
    density: Density,
}

impl RenderOnce for DisplayCopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            SharedString::from(format!("{}-state", self.id)),
            cx,
            |_, _| DisplayCopyState::default(),
        );
        let is_copied = state.read(cx).is_copied();
        let copy_val = self.value;
        let copy_cb = self.on_copy;

        Button::icon_square(if is_copied { "check" } else { "copy" })
            .id(self.id)
            .compact()
            .selected(is_copied)
            .disabled(self.disabled)
            .tooltip(if is_copied { "Copied!" } else { "Copy value" })
            .when(!self.pass_through, |b| {
                b.on_click(move |w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_val.to_string()));
                    state.update(cx, |st, cx| {
                        st.mark_copied();
                        cx.notify();
                    });
                    let weak = state.downgrade();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(COPIED_FEEDBACK_DURATION)
                            .await;
                        cx.update(|cx| {
                            let _ = weak.update(cx, |_, cx| cx.notify());
                        });
                    })
                    .detach();
                    if let Some(ref cb) = copy_cb {
                        cb(copy_val.clone(), w, cx);
                    }
                })
            })
            .theme(self.theme)
            .density(self.density)
    }
}

/// 13. Read-only value display sub-component (`Frame` / `Text` + optional socket dot & copy button).
pub struct NodeDisplay {
    key: SharedString,
    value: SharedString,
    label: Option<SharedString>,
    show_label: bool,
    mono: bool,
    socket_type: Option<SocketTypeUi>,
    copyable: bool,
    tooltip: Option<SharedString>,
    visible: bool,
    layout: NodeFieldLayout,
    on_copy: Option<SharedCallback>,
}

impl NodeDisplay {
    pub fn new(key: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        let key: SharedString = key.into();
        Self {
            label: Some(key.clone()),
            key,
            value: value.into(),
            show_label: true,
            mono: true,
            socket_type: None,
            copyable: false,
            tooltip: None,
            visible: true,
            layout: NodeFieldLayout::Inline,
            on_copy: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    pub fn socket_type(mut self, ty: SocketTypeUi) -> Self {
        self.socket_type = Some(ty);
        self
    }

    pub fn copyable(mut self, copyable: bool) -> Self {
        self.copyable = copyable;
        self
    }

    pub fn tooltip(mut self, title: impl Into<SharedString>) -> Self {
        self.tooltip = Some(title.into());
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn layout(mut self, layout: NodeFieldLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn on_copy(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(cb));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let field_id = ctx.field_id(&self.key);
        let theme = ctx.theme;
        let sizes = theme.control_sizes(ctx.density);
        let gap = theme.frame.gap(FrameTier::Small);

        let mut val_text = Text::new(self.value.clone())
            .sm()
            .secondary()
            .truncate()
            .theme(theme.clone());
        if self.mono {
            val_text = val_text.mono();
        }

        let value_box = div()
            .h(px(sizes.field_row))
            .px(px(sizes.inset_x_compact))
            .rounded(px(theme.frame.radius(FrameTier::Small)))
            .bg(to_hsla(theme.field.bg))
            .border_1()
            .border_color(to_hsla(theme.field.border))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(gap))
            .when_some(self.socket_type, |d, ty| {
                let dot_size = px(sizes.icon_xs * 0.8);
                d.child(
                    div()
                        .w(dot_size)
                        .h(dot_size)
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(to_hsla(ty.color(theme))),
                )
            })
            .child(div().flex_1().min_w_0().overflow_hidden().child(val_text));

        let control: AnyElement = if self.copyable {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(gap))
                .child(value_box.flex_1().min_w_0())
                .child(div().flex_shrink_0().child(DisplayCopyButton {
                    id: SharedString::from(format!("{field_id}-copy")),
                    value: self.value,
                    disabled: ctx.node_disabled,
                    pass_through: ctx.pass_through_clicks,
                    on_copy: self.on_copy,
                    theme: theme.clone(),
                    density: ctx.density,
                }))
                .into_any_element()
        } else {
            value_box.w_full().min_w_0().into_any_element()
        };

        let mut meta = FieldMeta::new(self.key, self.layout);
        meta.label = self.label;
        meta.show_label = self.show_label;
        meta.socket_key = None;
        meta.tooltip = self.tooltip;
        meta.visible = self.visible;

        render_field_shell(
            ctx, &meta, false, None, false, false, false, false, None, None, control,
        )
    }
}

impl_into_node_item!(NodeDisplay, Display);

/// 14. Visual preview container sub-component (image, fill, or path preview inside `NodeCard`).
pub struct NodePreview {
    key: SharedString,
    label: Option<SharedString>,
    show_label: bool,
    height: Pixels,
    fill_height: bool,
    checkerboard: bool,
    bordered: bool,
    visible: bool,
    content: AnyElement,
}

impl NodePreview {
    pub fn new(key: impl Into<SharedString>, content: impl IntoElement) -> Self {
        Self {
            key: key.into(),
            label: None,
            show_label: true,
            height: px(88.0),
            fill_height: false,
            checkerboard: false,
            bordered: true,
            visible: true,
            content: content.into_any_element(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    /// When `true`, the stacked shell is `flex_1` / `min_h_0` and the preview fills it.
    /// [`Self::height`] stays the minimum. Defaults to `false` (fixed height).
    pub fn fill_height(mut self, fill: bool) -> Self {
        self.fill_height = fill;
        self
    }

    pub fn checkerboard(mut self, enabled: bool) -> Self {
        self.checkerboard = enabled;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let theme = ctx.theme;
        let radius = px(theme.frame.radius(FrameTier::Small));
        let checker_a = to_hsla(theme.field.bg);
        let checker_b = to_hsla(theme.border.opacity(0.32));

        let preview_h = px(self.height.as_f32() * theme.ui_scale);
        // Round only the well. The image sits in the padded inset with square corners,
        // so it is not masked by the corner curve.
        let mut well = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .bg(to_hsla(theme.field.bg))
            .overflow_hidden()
            .when(self.bordered, |d| {
                d.border_1().border_color(to_hsla(theme.field.border))
            });

        if self.checkerboard {
            let cell = (8.0 * theme.ui_scale).max(2.0);
            well = well.child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let cols = (bounds.size.width.as_f32() / cell).ceil() as usize;
                        let rows = (bounds.size.height.as_f32() / cell).ceil() as usize;
                        for r in 0..rows {
                            for c in 0..cols {
                                let col = if (r + c) % 2 == 0 {
                                    checker_a
                                } else {
                                    checker_b
                                };
                                let b = gpui::Bounds::new(
                                    point(
                                        bounds.origin.x + px(c as f32 * cell),
                                        bounds.origin.y + px(r as f32 * cell),
                                    ),
                                    size(px(cell), px(cell)),
                                );
                                window.paint_quad(fill(b, col));
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        let box_el = div()
            .relative()
            .w_full()
            .when(self.fill_height, |d| d.flex_1().min_h(preview_h))
            .when(!self.fill_height, |d| d.h(preview_h))
            .child(well)
            .child(
                div()
                    .absolute()
                    .top(radius)
                    .left(radius)
                    .right(radius)
                    .bottom(radius)
                    .child(self.content),
            );

        let mut meta = FieldMeta::new(self.key, NodeFieldLayout::Stacked);
        meta.label = self.label;
        meta.show_label = self.show_label;
        meta.socket_key = None;
        meta.visible = self.visible;
        meta.fill_height = self.fill_height;

        render_field_shell(
            ctx,
            &meta,
            false,
            None,
            false,
            false,
            false,
            false,
            None,
            None,
            box_el.into_any_element(),
        )
    }
}

impl_into_node_item!(NodePreview, Preview);

/// 15. Async task progress sub-component (`ProgressBar` wrapper).
pub struct NodeProgress {
    key: SharedString,
    value: f32,
    label: Option<SharedString>,
    show_label: bool,
    show_percent: bool,
    color: Option<Color>,
    visible: bool,
}

impl NodeProgress {
    pub fn new(key: impl Into<SharedString>, value: f32) -> Self {
        let key: SharedString = key.into();
        Self {
            label: Some(key.clone()),
            key,
            value,
            show_label: true,
            show_percent: true,
            color: None,
            visible: true,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn show_percent(mut self, show: bool) -> Self {
        self.show_percent = show;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let _ = &self.key;
        let mut pb = ProgressBar::new(self.value)
            .show_percent(self.show_percent)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        if self.show_label
            && let Some(lbl) = self.label
            && !lbl.is_empty()
        {
            pb = pb.label(lbl);
        }
        if let Some(c) = self.color {
            pb = pb.color(c);
        }

        Some(pb.into_any_element())
    }
}

impl_into_node_item!(NodeProgress, Progress);

/// 16. Status badge/banner sub-component (`Badge` / status tint).
pub struct NodeStatus {
    key: SharedString,
    kind: NodeStatusKind,
    text: SharedString,
    icon: Option<SharedString>,
    filled: bool,
    visible: bool,
}

impl NodeStatus {
    pub fn new(
        key: impl Into<SharedString>,
        kind: NodeStatusKind,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            key: key.into(),
            kind,
            text: text.into(),
            icon: None,
            filled: true,
            visible: true,
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn filled(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let _ = &self.key;
        let (default_icon, color) = self.kind.default_icon_and_color(ctx.theme);
        let icon_name = self.icon.unwrap_or_else(|| default_icon.into());

        let badge = Badge::new(self.text)
            .icon(icon_name)
            .color(color)
            .filled(self.filled)
            .theme(ctx.theme.clone())
            .density(ctx.density);

        Some(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .child(badge)
                .into_any_element(),
        )
    }
}

impl_into_node_item!(NodeStatus, Status);

// ---------------------------------------------------------------------------
// Category 4: Layout & Escape Hatch
// ---------------------------------------------------------------------------

type ReorderCallback = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

#[derive(Clone)]
struct NodeSectionDrag {
    group_id: SharedString,
    from_index: usize,
    label: SharedString,
    theme: Theme,
    density: Density,
}

impl gpui::Render for NodeSectionDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let sizes = self.theme.control_sizes(self.density);
        Frame::small()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .row()
            .align_center()
            .theme(self.theme.clone())
            .density(self.density)
            .child(
                Icon::new("grip-vertical")
                    .size(px(sizes.icon_xs))
                    .color(self.theme.text.muted)
                    .theme(self.theme.clone()),
            )
            .child(
                Text::new(self.label.clone())
                    .xs()
                    .semibold()
                    .primary()
                    .truncate()
                    .theme(self.theme.clone()),
            )
    }
}

struct NodeSectionAction {
    id: SharedString,
    icon: SharedString,
    tooltip: SharedString,
    disabled: bool,
    on_click: ActionCallback,
}

struct NodeSectionReorder {
    group_id: SharedString,
    index: usize,
    label: SharedString,
    on_reorder: ReorderCallback,
}

/// 17. Collapsible section grouping sub-component inside [`NodeCard`](crate::node_card::NodeCard).
pub struct NodeSection {
    key: SharedString,
    title: SharedString,
    subtitle: Option<SharedString>,
    show_header: bool,
    collapsible: bool,
    collapsed: bool,
    dimmed: bool,
    visible: bool,
    on_toggle: Option<BoolCallback>,
    header_actions: Vec<NodeSectionAction>,
    reorder: Option<NodeSectionReorder>,
    items: Vec<NodeItem>,
}

impl NodeSection {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            show_header: true,
            collapsible: true,
            collapsed: false,
            dimmed: false,
            visible: true,
            on_toggle: None,
            header_actions: Vec::new(),
            reorder: None,
            items: Vec::new(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Shows or hides the section header. When `false`, the body is always shown and any
    /// `.reorder(...)` handle renders vertically centered on the leading edge of the box.
    pub fn show_header(mut self, show: bool) -> Self {
        self.show_header = show;
        self
    }

    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn on_toggle(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(cb));
        self
    }

    /// Appends a compact icon-only button (`Button::icon_square`) to the section header.
    pub fn header_action_icon(
        mut self,
        id: impl Into<SharedString>,
        icon: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
        disabled: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.header_actions.push(NodeSectionAction {
            id: id.into(),
            icon: icon.into(),
            tooltip: tooltip.into(),
            disabled,
            on_click: Rc::new(on_click),
        });
        self
    }

    /// Enables drag-to-reorder between sibling [`NodeSection`]s sharing `group_id`.
    pub fn reorder(
        mut self,
        group_id: impl Into<SharedString>,
        index: usize,
        label: impl Into<SharedString>,
        on_reorder: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.reorder = Some(NodeSectionReorder {
            group_id: group_id.into(),
            index,
            label: label.into(),
            on_reorder: Rc::new(on_reorder),
        });
        self
    }

    pub fn child(mut self, item: impl Into<NodeItem>) -> Self {
        self.items.push(item.into());
        self
    }

    pub fn optional_child(mut self, item: Option<impl Into<NodeItem>>) -> Self {
        if let Some(it) = item {
            self.items.push(it.into());
        }
        self
    }

    pub fn children<I>(mut self, items: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<NodeItem>,
    {
        self.items.extend(items.into_iter().map(Into::into));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let field_id = ctx.field_id(&self.key);
        let theme = ctx.theme;
        let sizes = theme.control_sizes(ctx.density);
        let pad = theme.frame.medium.padding;
        let gap = theme.frame.gap(FrameTier::Small);
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());

        let accent_border = to_hsla(theme.accent);
        let accent_bg = to_hsla(theme.accent.opacity(0.1));
        let drag_handle = self
            .reorder
            .as_ref()
            .filter(|_| !ctx.pass_through_clicks)
            .map(|reorder| {
                let drag_payload = NodeSectionDrag {
                    group_id: reorder.group_id.clone(),
                    from_index: reorder.index,
                    label: reorder.label.clone(),
                    theme: theme.clone(),
                    density: ctx.density,
                };
                div()
                    .id(SharedString::from(format!("{field_id}-drag")))
                    .flex_shrink_0()
                    .cursor_grab()
                    .on_drag(drag_payload, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Icon::new("grip-vertical")
                            .size(px(sizes.icon_xs))
                            .color(theme.text.muted)
                            .theme(theme.clone()),
                    )
            });

        let mut section_shell = div()
            .id(SharedString::from(format!("{field_id}-sec-shell")))
            .w_full()
            .flex_shrink_0()
            .p(px(pad))
            .rounded(small_r)
            .bg(to_hsla(theme.field.bg.opacity(0.45)))
            .border_1()
            .border_color(to_hsla(theme.border))
            .flex()
            .when(self.show_header, |d| d.flex_col().gap(px(gap)))
            .when(!self.show_header, |d| {
                d.flex_row().items_center().gap(px(gap))
            })
            .when_some(
                self.reorder.filter(|_| !ctx.pass_through_clicks),
                |shell, reorder| {
                    let over_group = reorder.group_id.clone();
                    let over_idx = reorder.index;
                    let drop_group = reorder.group_id;
                    let drop_idx = reorder.index;
                    let on_reorder = reorder.on_reorder;
                    shell
                        .drag_over::<NodeSectionDrag>(move |style, drag, _, _| {
                            if drag.group_id == over_group && drag.from_index != over_idx {
                                style.border_color(accent_border).bg(accent_bg)
                            } else {
                                style
                            }
                        })
                        .on_drop::<NodeSectionDrag>(move |drag, window, cx| {
                            if drag.group_id == drop_group && drag.from_index != drop_idx {
                                on_reorder(drag.from_index, drop_idx, window, cx);
                            }
                        })
                },
            );

        if self.show_header {
            let can_toggle = self.collapsible && !ctx.pass_through_clicks;
            let next_collapsed = !self.collapsed;

            let mut header = div()
                .id(SharedString::from(format!("{field_id}-sec-hdr")))
                .w_full()
                .min_h(px(sizes.chip))
                .px(px(pad))
                .rounded(small_r)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(gap))
                .when(can_toggle, |d| {
                    d.cursor_pointer().hover(move |s| s.bg(hover_bg)).when_some(
                        self.on_toggle,
                        |el, cb| {
                            el.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                cb(next_collapsed, w, cx);
                            })
                        },
                    )
                });

            if let Some(handle) = drag_handle {
                header = header.child(handle);
            }

            if self.collapsible {
                header = header.child(
                    Icon::new(if self.collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    })
                    .size(px(sizes.icon_xs))
                    .color(theme.text.muted)
                    .theme(theme.clone()),
                );
            }

            let mut title_row = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(gap))
                .when(self.dimmed, |d| d.opacity(0.5))
                .child(
                    Text::new(self.title)
                        .xs()
                        .semibold()
                        .secondary()
                        .truncate()
                        .theme(theme.clone()),
                );
            if let Some(subtitle) = self.subtitle {
                title_row = title_row.child(
                    Text::new(subtitle)
                        .xs()
                        .muted()
                        .truncate()
                        .theme(theme.clone()),
                );
            }
            header = header.child(title_row);

            for action in self.header_actions {
                let cb = action.on_click;
                let disabled = action.disabled || ctx.pass_through_clicks;
                let mut btn = Button::icon_square(action.icon)
                    .id(SharedString::from(format!("{field_id}-act-{}", action.id)))
                    .small()
                    .ghost()
                    .disabled(disabled)
                    .tooltip(action.tooltip)
                    .theme(theme.clone())
                    .density(ctx.density);
                if !disabled {
                    btn = btn.on_click(move |w, cx| cb(w, cx));
                }
                header = header.child(
                    div()
                        .flex_shrink_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(btn),
                );
            }

            section_shell = section_shell.child(header);
        } else if let Some(handle) = drag_handle {
            section_shell = section_shell.child(handle);
        }

        if !self.show_header || !self.collapsed {
            let mut body = div()
                .min_w_0()
                .when(self.show_header, |d| d.w_full())
                .when(!self.show_header, |d| d.flex_1())
                .flex()
                .flex_col()
                .gap(px(gap))
                .when(self.show_header && self.dimmed, |d| d.opacity(0.5));
            for item in self.items {
                if let Some(el) = item.render_with_ctx(ctx) {
                    body = body.child(el);
                }
            }
            section_shell = section_shell.child(body);
        }

        Some(section_shell.into_any_element())
    }
}

impl_into_node_item!(NodeSection, Section);

/// 18. Horizontal sub-row grouping multiple [`NodeItem`]s on one line.
pub struct NodeRow {
    key: SharedString,
    equal_width: bool,
    visible: bool,
    /// `grow` is false for [`.fixed_child`](Self::fixed_child) slots.
    items: Vec<(NodeItem, bool)>,
}

impl NodeRow {
    pub fn new(key: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            equal_width: true,
            visible: true,
            items: Vec::new(),
        }
    }

    pub fn equal_width(mut self, equal: bool) -> Self {
        self.equal_width = equal;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn child(mut self, item: impl Into<NodeItem>) -> Self {
        self.items.push((item.into(), true));
        self
    }

    /// A slot that stays at its content width. Growing siblings still share the rest.
    pub fn fixed_child(mut self, item: impl Into<NodeItem>) -> Self {
        self.items.push((item.into(), false));
        self
    }

    pub fn optional_child(mut self, item: Option<impl Into<NodeItem>>) -> Self {
        if let Some(it) = item {
            self.items.push((it.into(), true));
        }
        self
    }

    pub fn children<I>(mut self, items: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<NodeItem>,
    {
        self.items
            .extend(items.into_iter().map(|item| (item.into(), true)));
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let _ = &self.key;
        let row_ctx = ctx.without_fixed_label_width();
        let has_fixed = self.items.iter().any(|(_, grow)| !grow);
        let mut row = Row::new()
            .gap_small()
            .fill()
            .align_center(has_fixed)
            .theme(ctx.theme.clone());
        let mut any_visible = false;
        for (item, grow) in self.items {
            if let Some(el) = item.render_with_ctx(&row_ctx) {
                any_visible = true;
                row = row.child(
                    div()
                        .min_w_0()
                        .when(grow && self.equal_width, |d| d.flex_1())
                        .when(!grow, |d| d.flex_shrink_0())
                        .child(el),
                );
            }
        }
        any_visible.then(|| div().w_full().flex_shrink_0().child(row).into_any_element())
    }
}

impl_into_node_item!(NodeRow, Row);

/// 19. Hairline divider inside [`NodeCard`](crate::node_card::NodeCard) with optional centered label.
pub struct NodeDivider {
    label: Option<SharedString>,
    visible: bool,
}

impl Default for NodeDivider {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeDivider {
    pub fn new() -> Self {
        Self {
            label: None,
            visible: true,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        if let Some(lbl) = self.label {
            Some(
                Row::new()
                    .gap_small()
                    .fill()
                    .theme(ctx.theme.clone())
                    .child(
                        div()
                            .flex_1()
                            .child(Divider::horizontal().theme(ctx.theme.clone())),
                    )
                    .child(
                        Text::new(lbl)
                            .xs()
                            .muted()
                            .nowrap()
                            .theme(ctx.theme.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Divider::horizontal().theme(ctx.theme.clone())),
                    )
                    .into_any_element(),
            )
        } else {
            Some(
                Divider::horizontal()
                    .theme(ctx.theme.clone())
                    .into_any_element(),
            )
        }
    }
}

impl_into_node_item!(NodeDivider, Divider);

/// 20. Escape-hatch wrapper placing any GPUI element inside [`NodeCard`](crate::node_card::NodeCard).
pub struct NodeCustom {
    key: SharedString,
    label: Option<SharedString>,
    show_label: bool,
    stop_propagation: bool,
    visible: bool,
    element: AnyElement,
}

impl NodeCustom {
    pub fn new(key: impl Into<SharedString>, element: impl IntoElement) -> Self {
        Self {
            key: key.into(),
            label: None,
            show_label: false,
            stop_propagation: true,
            visible: true,
            element: element.into_any_element(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self.show_label = true;
        self
    }

    pub fn show_label(mut self, show: bool) -> Self {
        self.show_label = show;
        self
    }

    pub fn stop_propagation(mut self, stop: bool) -> Self {
        self.stop_propagation = stop;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    fn render_with_ctx(self, ctx: &NodeFieldContext<'_>) -> Option<AnyElement> {
        if !self.visible {
            return None;
        }
        let pass_through = ctx.pass_through_clicks || !self.stop_propagation;
        let mut meta = FieldMeta::new(self.key, NodeFieldLayout::Stacked);
        meta.label = self.label;
        meta.show_label = self.show_label;
        meta.socket_key = None;
        meta.visible = self.visible;

        let custom_ctx = NodeFieldContext {
            pass_through_clicks: pass_through,
            ..*ctx
        };
        render_field_shell(
            &custom_ctx,
            &meta,
            false,
            None,
            false,
            false,
            false,
            false,
            None,
            None,
            self.element,
        )
    }
}

impl_into_node_item!(NodeCustom, Custom);

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::div;

    #[test]
    fn clamp_range_min_and_max_respect_bounds_and_min_gap() {
        let bounds = 0.0..=10.0;
        assert_eq!(clamp_range_min(8.0, 6.0, &bounds, 1.0), (5.0, 6.0));
        assert_eq!(clamp_range_min(-5.0, 6.0, &bounds, 1.0), (0.0, 6.0));
        assert_eq!(clamp_range_max(4.0, 2.0, &bounds, 1.5), (4.0, 5.5));
        assert_eq!(clamp_range_max(4.0, 20.0, &bounds, 1.5), (4.0, 10.0));
    }

    #[test]
    fn resolve_driven_checks_connected_input_sockets_and_source_map() {
        let theme = Theme::duckx_light();
        let node_id = SharedString::from("n1");
        let sockets = vec![
            SocketDefUi::input("scale", "Scale", SocketTypeUi::Number).connected(true),
            SocketDefUi::input("count", "Count", SocketTypeUi::Number).connected(false),
            SocketDefUi::output("scale", "Scale Out", SocketTypeUi::Number).connected(true),
        ];
        let sources = vec![(
            SharedString::from("scale"),
            SharedString::from("Math.Result"),
        )];
        let ctx = NodeFieldContext {
            node_id: &node_id,
            theme: &theme,
            popover_theme: &theme,
            density: Density::Desktop,
            label_width: Some(px(76.0)),
            connected_inputs: &sockets,
            driven_sources: &sources,
            node_disabled: false,
            pass_through_clicks: false,
            on_field_context_menu: None,
            expose_sockets: &[],
            exposed_sockets: &[],
            on_expose_socket: None,
        };

        assert_eq!(
            ctx.resolve_driven(Some(&SharedString::from("scale")), false, None),
            (true, Some(SharedString::from("Math.Result")))
        );
        assert_eq!(
            ctx.resolve_driven(Some(&SharedString::from("count")), false, None),
            (false, None)
        );
        assert_eq!(
            ctx.resolve_driven(
                Some(&SharedString::from("count")),
                true,
                Some(&SharedString::from("Manual Override"))
            ),
            (true, Some(SharedString::from("Manual Override")))
        );
    }

    #[test]
    fn field_defaults_and_item_conversions_work_for_all_20_variants() {
        let items: Vec<NodeItem> = vec![
            NodeField::button("btn", "Run").into(),
            NodeField::int("i", 5, 0..=10).default_value(2).into(),
            NodeField::float("f", 1.5, 0.0..=5.0).slider(true).into(),
            NodeField::string("s", "abc").max_len(12).into(),
            NodeField::bool("b", true).checkbox().into(),
            NodeField::dropdown_options("dd", vec![DropdownOption::new("a", "A")], None).into(),
            NodeField::color("col", Color::WHITE).into(),
            NodeField::vec2("v2", [1.0, 2.0], 0.0..=10.0).into(),
            NodeField::segmented("seg", vec![SegmentedOption::new("A")], 0).into(),
            NodeField::range("rng", (0.2, 0.8), 0.0..=1.0).into(),
            NodeField::file_path("fp", "img.png").into(),
            NodeField::matrix("mat", 3, 3, vec![0.0; 9]).into(),
            NodeField::display("disp", "42 px").into(),
            NodeField::preview("prev", div()).into(),
            NodeField::progress("prog", 0.5).into(),
            NodeField::status("st", NodeStatusKind::Success, "OK").into(),
            NodeField::section("sec", "Advanced").into(),
            NodeField::row("row").into(),
            NodeField::divider().into(),
            NodeField::custom("cust", div()).into(),
        ];
        assert_eq!(items.len(), 20);
    }

    #[test]
    fn node_preview_fill_height_defaults_false_and_builder_sets_true() {
        let preview = NodePreview::new("preview", div());
        assert!(!preview.fill_height);
        assert!(preview.fill_height(true).fill_height);
    }

    #[gpui::test]
    fn node_dropdown_scrolls_without_zooming_canvas(cx: &mut gpui::TestAppContext) {
        use std::cell::{Cell, RefCell};

        use gpui::{Bounds, Modifiers, MouseButton, ScrollDelta, ScrollEvent, canvas, point};

        use crate::canvas::CanvasStage;
        use crate::node_card::NodeCard;

        struct DropdownOverCanvas {
            canvas_scrolls: Rc<Cell<usize>>,
            selected: Rc<RefCell<Option<SharedString>>>,
            card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
        }

        impl gpui::Render for DropdownOverCanvas {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let scrolls = self.canvas_scrolls.clone();
                let selected_cb = self.selected.clone();
                let card_bounds = self.card_bounds.clone();
                let options: Vec<DropdownOption> = (0..16)
                    .map(|i| DropdownOption::new(format!("opt-{i}"), format!("Option {i}")))
                    .collect();

                let card = NodeCard::new("node-1", "Layers").width(px(240.0)).child(
                    NodeField::dropdown_options(
                        "blend",
                        options,
                        Some(SharedString::from("opt-0")),
                    )
                    .show_label(false)
                    .open(true)
                    .max_menu_height(px(120.0))
                    .on_select(move |val, _, _| {
                        *selected_cb.borrow_mut() = Some(val);
                    }),
                );

                div()
                    .relative()
                    .size_full()
                    .child(CanvasStage::new(vec![]).on_scroll(move |_, _, _, _| {
                        scrolls.set(scrolls.get() + 1);
                    }))
                    .child(
                        div().absolute().left(px(40.0)).top(px(40.0)).child(
                            div()
                                .relative()
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            card_bounds.set(Some(bounds));
                                            bounds
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(card),
                        ),
                    )
            }
        }

        let canvas_scrolls = Rc::new(Cell::new(0usize));
        let selected = Rc::new(RefCell::new(None));
        let card_bounds = Rc::new(Cell::new(None));
        let scrolls_ref = canvas_scrolls.clone();
        let selected_ref = selected.clone();
        let card_bounds_ref = card_bounds.clone();

        let (_view, cx) = cx.add_window_view(move |_, _| DropdownOverCanvas {
            canvas_scrolls: scrolls_ref,
            selected: selected_ref,
            card_bounds: card_bounds_ref,
        });

        // Two frames: frame 1 measures trigger_bounds; frame 2 paints the deferred dropdown menu.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let cb = card_bounds.get().expect("card bounds should be measured");
        let in_menu_top = point(cb.left() + px(60.0), cb.bottom() + px(18.0));

        // 1. Scrolling inside the open dropdown menu must not propagate to CanvasStage.
        cx.simulate_event(ScrollEvent {
            position: in_menu_top,
            delta: ScrollDelta::Lines(point(0.0, -5.0)),
            ..Default::default()
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(canvas_scrolls.get(), 0);

        // 2. Clicking near the top of the scrolled menu must pick an item past opt-0.
        cx.simulate_mouse_down(in_menu_top, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let picked = selected
            .borrow()
            .clone()
            .expect("clicking inside the menu should select an option");
        assert_ne!(
            picked.as_ref(),
            "opt-0",
            "dropdown list should have scrolled past opt-0 before click"
        );

        // 3. Scrolling on empty canvas outside the node and dropdown still reaches CanvasStage.
        cx.simulate_event(ScrollEvent {
            position: point(px(600.0), px(500.0)),
            delta: ScrollDelta::Lines(point(0.0, 1.0)),
            ..Default::default()
        });
        assert_eq!(canvas_scrolls.get(), 1);
    }

    #[test]
    fn node_field_state_key_defaults_to_key_and_can_be_overridden() {
        let default_field = NodeField::color_fill("color", ColorFill::Solid(Color::WHITE));
        assert_eq!(default_field.meta.key.as_ref(), "color");
        assert_eq!(default_field.meta.state_key().as_ref(), "color");

        let overridden =
            NodeField::color_fill("color", ColorFill::Solid(Color::WHITE)).state_key("fill");
        assert_eq!(overridden.meta.key.as_ref(), "color");
        assert_eq!(overridden.meta.state_key().as_ref(), "fill");
    }

    #[gpui::test]
    fn node_color_fill_keeps_picker_open_when_switching_solid_and_gradient(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::{Cell, RefCell};

        use gpui::{Bounds, Modifiers, MouseButton, canvas, point};

        use crate::node_card::NodeCard;

        struct ColorModeNode {
            fill: Rc<RefCell<ColorFill>>,
            card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
            toggles: Rc<Cell<usize>>,
        }

        impl gpui::Render for ColorModeNode {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let current_fill = self.fill.borrow().clone();
                let is_gradient = current_fill.is_gradient();
                let (key, label) = if is_gradient {
                    ("gradient", "Gradient")
                } else {
                    ("color", "Color")
                };
                let fill_ref = self.fill.clone();
                let toggles_ref = self.toggles.clone();
                let view = cx.entity();
                let card_bounds = self.card_bounds.clone();

                let card = NodeCard::new("node-color", "Color").width(px(240.0)).child(
                    NodeField::color_fill(key, current_fill)
                        .state_key("fill")
                        .label(label)
                        .on_toggle_open(move |_, _| {
                            toggles_ref.set(toggles_ref.get() + 1);
                        })
                        .on_fill_change(move |next, _, cx| {
                            *fill_ref.borrow_mut() = next;
                            view.update(cx, |_, cx| cx.notify());
                        }),
                );

                div()
                    .w(px(800.0))
                    .h(px(700.0))
                    .p(px(24.0))
                    .flex()
                    .flex_row()
                    .items_start()
                    .child(
                        div()
                            .relative()
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        card_bounds.set(Some(bounds));
                                        bounds
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(card),
                    )
            }
        }

        let fill = Rc::new(RefCell::new(ColorFill::Solid(Color::rgb8(128, 128, 128))));
        let card_bounds = Rc::new(Cell::new(None));
        let toggles = Rc::new(Cell::new(0usize));
        let fill_ref = fill.clone();
        let card_bounds_ref = card_bounds.clone();
        let toggles_ref = toggles.clone();

        let (_view, cx) = cx.add_window_view(move |_, _| ColorModeNode {
            fill: fill_ref,
            card_bounds: card_bounds_ref,
            toggles: toggles_ref,
        });

        let vp = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.viewport_size()
        });
        let cb = card_bounds.get().expect("card bounds should be measured");

        // 1. Click the ColorPicker trigger chip (right-aligned inside the card row) to open it.
        let trigger_pt = point(cb.right() - px(40.0), cb.bottom() - px(20.0));
        cx.simulate_mouse_down(trigger_pt, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(trigger_pt, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            toggles.get(),
            1,
            "clicking trigger at {trigger_pt:?} inside card {cb:?} (vp {vp:?}) should toggle ColorPicker"
        );
        cx.background_executor
            .advance_clock(Duration::from_millis(300));
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 2. Click the "Gradient" segment in the open popover (top right of the 308px panel).
        // `snap_to_window_with_margin(CHROME_GAP = 10px)` clamps the panel top to `10px`,
        // placing the inline grip + Solid/Gradient segmented control at `y = 24..48px`.
        let panel_y = px(36.0);
        let grad_seg_pt = point(cb.right() + px(110.0), panel_y);
        cx.simulate_mouse_down(grad_seg_pt, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(grad_seg_pt, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            fill.borrow().is_gradient(),
            "clicking Gradient segment at {grad_seg_pt:?} (card {cb:?}, trigger {trigger_pt:?}, vp {vp:?}) should switch fill to LinearGradient"
        );

        // 3. Without reopening the trigger, click the "Solid" segment to prove the popover stayed open.
        let solid_seg_pt = point(cb.right() - px(32.0), panel_y);
        cx.simulate_mouse_down(solid_seg_pt, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(solid_seg_pt, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            !fill.borrow().is_gradient(),
            "popover must stay open across key change so Solid segment at {solid_seg_pt:?} (card {cb:?}, vp {vp:?}) can switch back"
        );
    }
}
