//! Composable [`NodeCard`] container (`FrameTier::Medium` body, `FrameTier::Small` title bar,
//! optional border-centered `get_socket()` output rail aligned with `SocketStack`, and automatic
//! [`NodeSocketOverlay::attached`] + `driven` propagation for [`NodeItem`] children).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, CursorStyle, Font, FontWeight, IntoElement, MouseButton, ParentElement,
    Pixels, Point, RenderOnce, SharedString, Size, Styled, TextRun, Window, canvas, div, px,
};
use gpui_duckx_primitives::{
    Button, Icon, Text, Tooltip, elevation_shadows, resolve_theme, to_hsla,
};
use gpui_duckx_theme::{
    Color, Density, Elevation, FrameTier, TextSize, Theme, UI_FONT_FAMILY, layout,
};

use crate::node_fields::{
    ExposeSocketCallback, FieldContextMenuCallback, NodeFieldContext, NodeFieldContextMenu,
    NodeItem,
};
use crate::nodes::{NodeSocketOverlay, SocketDefUi, SocketDirectionUi};
use crate::selection::ScaleHandle;

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type BoolCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type PointCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type MeasureCallback = Rc<dyn Fn(Size<Pixels>, &mut App)>;
type OverlaySocketCallback = Rc<dyn Fn(SocketDirectionUi, SharedString, &mut Window, &mut App)>;
type OverlaySocketPointCallback =
    Rc<dyn Fn(SocketDirectionUi, SharedString, Point<Pixels>, &mut Window, &mut App)>;
type FrameResizeCallback = Rc<dyn Fn(ScaleHandle, Point<Pixels>, &mut Window, &mut App)>;

/// Which edges of a [`NodeCard`] accept a frame resize. Grips stay invisible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeFrameResize {
    /// Left and right edges (`ScaleHandle::West`, `ScaleHandle::East`).
    Width,
    /// Four edges, then four corners. No move grip and no painted handles.
    Both,
}

impl NodeFrameResize {
    fn handles(self) -> &'static [ScaleHandle] {
        match self {
            Self::Width => &[ScaleHandle::West, ScaleHandle::East],
            Self::Both => &[
                ScaleHandle::North,
                ScaleHandle::East,
                ScaleHandle::South,
                ScaleHandle::West,
                ScaleHandle::NorthWest,
                ScaleHandle::NorthEast,
                ScaleHandle::SouthEast,
                ScaleHandle::SouthWest,
            ],
        }
    }
}

const OUTPUT_RAIL_HIT_WIDTH: f32 = 10.0;
const OUTPUT_RAIL_BAR_WIDTH: f32 = 3.0;
/// Floor for the shared inline label column when every label is short.
const NODE_LABEL_WIDTH_MIN: f32 = 76.0;
/// Room reserved for the inline control when auto-fitting long labels.
const NODE_LABEL_CONTROL_MIN: f32 = 72.0;

/// How [`NodeCard`] sizes the shared inline label column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum NodeCardLabelWidth {
    /// Fit the longest visible inline label, at least [`NODE_LABEL_WIDTH_MIN`].
    #[default]
    Auto,
    /// Caller-specified column width.
    Fixed(Pixels),
    /// Each label keeps its own content width.
    Intrinsic,
}

/// Visual connection-flow state of a [`NodeCard`] on the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum NodeFlowState {
    #[default]
    Idle,
    PickingOutput,
    WireSource(Color),
    TargetCandidate,
    PickingInput(Color),
    Error,
}

/// Composable Item-Builder node card container (`DESIGN.md` §3, §6.4, §9.2).
#[derive(IntoElement)]
pub struct NodeCard {
    id: SharedString,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<SharedString>,
    accent: Option<Color>,
    width: Pixels,
    height: Option<Pixels>,
    min_width: Option<Pixels>,
    max_width: Option<Pixels>,
    label_width: NodeCardLabelWidth,
    selected: bool,
    collapsed: bool,
    bypassed: bool,
    disabled: bool,
    dragging: bool,
    flow_state: NodeFlowState,
    show_output_rail: Option<bool>,
    show_socket_overlay: bool,
    sockets: Vec<SocketDefUi>,
    active_input: Option<SharedString>,
    active_output: Option<SharedString>,
    driven_sources: Vec<(SharedString, SharedString)>,
    header_actions: Vec<AnyElement>,
    pin_selected: bool,
    on_pin: Option<ActionCallback>,
    items: Vec<NodeItem>,
    footer: Option<AnyElement>,
    on_click: Option<ActionCallback>,
    on_double_click: Option<ActionCallback>,
    on_secondary_click: Option<ActionCallback>,
    on_title_context_menu: Option<PointCallback>,
    on_field_context_menu: Option<FieldContextMenuCallback>,
    expose_sockets: Vec<SharedString>,
    exposed_sockets: Vec<SharedString>,
    on_expose_socket: Option<ExposeSocketCallback>,
    on_header_drag_start: Option<PointCallback>,
    on_collapse_toggle: Option<BoolCallback>,
    on_output_rail_click: Option<ActionCallback>,
    on_socket_click: Option<OverlaySocketCallback>,
    on_socket_down: Option<OverlaySocketPointCallback>,
    on_socket_up: Option<OverlaySocketCallback>,
    on_socket_right_click: Option<OverlaySocketCallback>,
    on_measure: Option<MeasureCallback>,
    frame_resize: Option<NodeFrameResize>,
    on_frame_resize: Option<FrameResizeCallback>,
    /// Body, header, and frame grips let clicks through to `on_click`.
    clicks_pass_through: bool,
    zoom: f32,
    /// Lower clamp for `zoom`. Canvas cards use `0.1`. A fitted pin may sit lower.
    zoom_floor: f32,
    /// Zoom scales the card and still draws the body below the collapse threshold.
    keep_body: bool,
    /// Scales theme and control metrics only. Outer width and height stay on `zoom`.
    metrics_scale: f32,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl NodeCard {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            accent: None,
            width: px(240.0),
            height: None,
            min_width: None,
            max_width: None,
            label_width: NodeCardLabelWidth::Auto,
            selected: false,
            collapsed: false,
            bypassed: false,
            disabled: false,
            dragging: false,
            flow_state: NodeFlowState::Idle,
            show_output_rail: None,
            show_socket_overlay: true,
            sockets: Vec::new(),
            active_input: None,
            active_output: None,
            driven_sources: Vec::new(),
            header_actions: Vec::new(),
            pin_selected: false,
            on_pin: None,
            items: Vec::new(),
            footer: None,
            on_click: None,
            on_double_click: None,
            on_secondary_click: None,
            on_title_context_menu: None,
            on_field_context_menu: None,
            expose_sockets: Vec::new(),
            exposed_sockets: Vec::new(),
            on_expose_socket: None,
            on_header_drag_start: None,
            on_collapse_toggle: None,
            on_output_rail_click: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
            on_measure: None,
            frame_resize: None,
            on_frame_resize: None,
            clicks_pass_through: false,
            zoom: 1.0,
            zoom_floor: 0.1,
            keep_body: false,
            metrics_scale: 1.0,
            theme: None,
            density: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn accent(mut self, accent: Color) -> Self {
        self.accent = Some(accent);
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = Some(width);
        self
    }

    pub fn max_width(mut self, width: Pixels) -> Self {
        self.max_width = Some(width);
        self
    }

    /// Sets the shared inline label column.
    ///
    /// By default the column fits the longest visible inline label and stays at least
    /// `76px`. `Some(width)` locks the column. `None` lets each label keep its own
    /// content width.
    pub fn label_width(mut self, width: Option<Pixels>) -> Self {
        self.label_width = match width {
            Some(width) => NodeCardLabelWidth::Fixed(width),
            None => NodeCardLabelWidth::Intrinsic,
        };
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    pub fn bypassed(mut self, bypassed: bool) -> Self {
        self.bypassed = bypassed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn dragging(mut self, dragging: bool) -> Self {
        self.dragging = dragging;
        self
    }

    pub fn flow_state(mut self, state: NodeFlowState) -> Self {
        self.flow_state = state;
        self
    }

    /// While a canvas place preview is armed, field clicks reach `on_click`
    /// instead of dragging the header or resizing the frame.
    pub fn clicks_pass_through(mut self, on: bool) -> Self {
        self.clicks_pass_through = on;
        self
    }

    pub fn show_output_rail(mut self, show: bool) -> Self {
        self.show_output_rail = Some(show);
        self
    }

    pub fn show_socket_overlay(mut self, show: bool) -> Self {
        self.show_socket_overlay = show;
        self
    }

    pub fn sockets(mut self, sockets: Vec<SocketDefUi>) -> Self {
        self.sockets = sockets;
        self
    }

    pub fn active_input(mut self, key: Option<SharedString>) -> Self {
        self.active_input = key;
        self
    }

    pub fn active_output(mut self, key: Option<SharedString>) -> Self {
        self.active_output = key;
        self
    }

    pub fn driven_source(
        mut self,
        socket_key: impl Into<SharedString>,
        source_label: impl Into<SharedString>,
    ) -> Self {
        self.driven_sources
            .push((socket_key.into(), source_label.into()));
        self
    }

    pub fn driven_sources<I, K, V>(mut self, sources: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<SharedString>,
        V: Into<SharedString>,
    {
        self.driven_sources
            .extend(sources.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    pub fn header_action(mut self, action: impl IntoElement) -> Self {
        self.header_actions.push(action.into_any_element());
        self
    }

    /// Trailing header pin. Drawn inside the card with the zoom-scaled theme, same as collapse.
    pub fn on_pin(mut self, pinned: bool, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.pin_selected = pinned;
        self.on_pin = Some(Rc::new(cb));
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

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
        self
    }

    /// Second click on the header or the card body. Used to enter a node group.
    pub fn on_double_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_double_click = Some(Rc::new(cb));
        self
    }

    /// Right-click while [`Self::clicks_pass_through`] is set. Used to cancel a place preview.
    pub fn on_secondary_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_secondary_click = Some(Rc::new(cb));
        self
    }

    pub fn on_title_context_menu(
        mut self,
        cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_title_context_menu = Some(Rc::new(cb));
        self
    }

    pub fn on_field_context_menu(
        mut self,
        cb: impl Fn(NodeFieldContextMenu, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_field_context_menu = Some(Rc::new(cb));
        self
    }

    /// Sockets that may show Pin / Unpin while this card is edited inside a group.
    pub fn expose_sockets(
        mut self,
        keys: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.expose_sockets = keys.into_iter().map(Into::into).collect();
        self
    }

    /// Sockets already published on the enclosing group.
    pub fn exposed_sockets(
        mut self,
        keys: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.exposed_sockets = keys.into_iter().map(Into::into).collect();
        self
    }

    /// Pin or unpin `socket_key` on the enclosing group.
    pub fn on_expose_socket(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_expose_socket = Some(Rc::new(cb));
        self
    }

    pub fn on_header_drag_start(
        mut self,
        cb: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_header_drag_start = Some(Rc::new(cb));
        self
    }

    pub fn on_collapse_toggle(
        mut self,
        cb: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_collapse_toggle = Some(Rc::new(cb));
        self
    }

    pub fn on_output_rail_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_output_rail_click = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_click(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_click = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_down(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_down = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_up(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_up = Some(Rc::new(cb));
        self
    }

    pub fn on_socket_right_click(
        mut self,
        cb: impl Fn(SocketDirectionUi, SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_socket_right_click = Some(Rc::new(cb));
        self
    }

    pub fn on_measure(mut self, cb: impl Fn(Size<Pixels>, &mut App) + 'static) -> Self {
        self.on_measure = Some(Rc::new(cb));
        self
    }

    /// Invisible frame grips. `Width` is west and east. `Both` is every edge and corner.
    /// Nothing is painted. The callback receives the unrotated [`ScaleHandle`] and window position.
    pub fn on_frame_resize(
        mut self,
        mode: NodeFrameResize,
        cb: impl Fn(ScaleHandle, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.frame_resize = Some(mode);
        self.on_frame_resize = Some(Rc::new(cb));
        self
    }

    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// Uniform scale that may sit below the canvas zoom floor, without hiding the body.
    ///
    /// A pinned card uses this so its frame fits the window and keeps its aspect ratio.
    pub fn fit_zoom(mut self, zoom: f32) -> Self {
        let z = if zoom.is_finite() && zoom > 0.0 {
            zoom.min(1.0)
        } else {
            1.0
        };
        self.zoom = z;
        self.zoom_floor = z.min(0.1);
        self.keep_body = true;
        self
    }

    /// Scales theme and control metrics. Outer width and height still follow [`Self::zoom`].
    pub fn metrics_scale(mut self, scale: f32) -> Self {
        self.metrics_scale = scale;
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    pub(crate) fn resolved_show_output_rail(&self) -> bool {
        self.show_output_rail.unwrap_or_else(|| {
            self.on_output_rail_click.is_some()
                || self
                    .sockets
                    .iter()
                    .any(|s| s.dir == SocketDirectionUi::Output)
        })
    }

    pub(crate) fn resolve_border_color(&self, theme: &Theme) -> Color {
        let active_accent = self.accent.unwrap_or(theme.accent);
        match self.flow_state {
            NodeFlowState::PickingOutput | NodeFlowState::TargetCandidate => active_accent,
            NodeFlowState::WireSource(c) | NodeFlowState::PickingInput(c) => c,
            NodeFlowState::Error => theme.status.error,
            NodeFlowState::Idle => {
                if self.selected {
                    active_accent
                } else {
                    theme.border
                }
            }
        }
    }
}

impl RenderOnce for NodeCard {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (base_theme, density) = resolve_theme(cx, self.theme.take(), self.density);
        let floor = if self.zoom_floor.is_finite() && self.zoom_floor > 0.0 {
            self.zoom_floor
        } else {
            0.1
        };
        let z = if self.zoom.is_finite() {
            self.zoom.clamp(floor, 8.0)
        } else {
            1.0
        };
        let metrics = if self.metrics_scale.is_finite() {
            self.metrics_scale.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let zoom_collapsed = !self.keep_body && z < crate::nodes::NODE_COLLAPSED_ZOOM_THRESHOLD;
        let theme_scale = z * metrics;
        let theme = if (theme_scale - 1.0).abs() > 1e-4 {
            base_theme.scaled(theme_scale)
        } else {
            base_theme.clone()
        };
        let sizes = theme.control_sizes(density);
        let card_width = self.width * z;
        let card_height = self.height.map(|h| h * z);
        let card_min_width = self.min_width.map(|w| w * z);
        let card_max_width = self.max_width.map(|w| w * z);
        let scaled_label_width = resolve_label_width(
            self.label_width,
            window,
            &theme,
            &self.items,
            card_width.as_f32(),
            z,
        );
        let content_collapsed = self.collapsed || zoom_collapsed;
        let med_pad = theme.frame.padding(FrameTier::Medium);
        let med_gap = theme.frame.gap(FrameTier::Medium);
        let med_radius = theme.frame.radius(FrameTier::Medium);
        let small_gap = theme.frame.gap(FrameTier::Small);
        let small_radius = theme.frame.radius(FrameTier::Small);
        let border_color = self.resolve_border_color(&theme);
        let show_rail = self.resolved_show_output_rail();
        let pass_through =
            self.flow_state == NodeFlowState::TargetCandidate || self.clicks_pass_through;
        let accent = self.accent.unwrap_or(theme.accent);

        let mut title_bar = div()
            .id(SharedString::from(format!("{}-title-bar", self.id)))
            .w_full()
            .min_w_0()
            .min_h(px(sizes.button_md))
            .px(px(sizes.inset_x_compact))
            .py(px(med_pad))
            .rounded(px(small_radius))
            .bg(to_hsla(theme.field.bg))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(small_gap));

        if self.dragging {
            title_bar = title_bar.cursor(CursorStyle::ClosedHand);
        } else if self.on_header_drag_start.is_some() {
            title_bar = title_bar.cursor(CursorStyle::OpenHand);
        }

        let double_click = self.on_double_click.clone();
        if let Some(drag_cb) = self.on_header_drag_start.clone()
            && !pass_through
        {
            let double_click = double_click.clone();
            title_bar = title_bar.on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                cx.stop_propagation();
                if ev.click_count >= 2
                    && let Some(double_click) = double_click.clone()
                {
                    double_click(w, cx);
                    return;
                }
                drag_cb(ev.position, w, cx);
            });
        }

        if let Some(title_menu_cb) = self.on_title_context_menu.clone()
            && !pass_through
        {
            title_bar = title_bar.on_mouse_down(MouseButton::Right, move |ev, w, cx| {
                cx.stop_propagation();
                title_menu_cb(ev.position, w, cx);
            });
        }

        if self.on_header_drag_start.is_some() {
            title_bar = title_bar.child(
                div().flex_shrink_0().child(
                    Icon::new("grip-vertical")
                        .size(px(sizes.icon_xs))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                ),
            );
        }

        if !zoom_collapsed && (self.on_collapse_toggle.is_some() || self.collapsed) {
            let next_collapsed = !self.collapsed;
            let mut collapse_btn = Button::icon_square(if self.collapsed {
                "chevron-right"
            } else {
                "chevron-down"
            })
            .id(SharedString::from(format!("{}-collapse", self.id)))
            .small()
            .ghost()
            .disabled(self.disabled)
            .tooltip(if self.collapsed {
                "Expand node"
            } else {
                "Collapse node"
            })
            .theme(theme.clone())
            .density(density);

            if !pass_through && let Some(cb) = self.on_collapse_toggle {
                collapse_btn = collapse_btn.on_click(move |w, cx| cb(next_collapsed, w, cx));
            }
            title_bar = title_bar.child(div().flex_shrink_0().child(collapse_btn));
        }

        if let Some(ic) = self.icon {
            title_bar = title_bar.child(
                div().flex_shrink_0().child(
                    Icon::new(ic)
                        .size(px(sizes.icon_xs))
                        .color(accent)
                        .theme(theme.clone()),
                ),
            );
        }

        title_bar = title_bar.child(
            div().flex_1().min_w_0().overflow_hidden().child(
                Text::new(self.title)
                    .sm()
                    .semibold()
                    .primary()
                    .nowrap()
                    .truncate()
                    .theme(theme.clone()),
            ),
        );

        if self.bypassed {
            title_bar = title_bar.child(
                div().flex_shrink_0().child(
                    Icon::new("eye-off")
                        .size(px(sizes.icon_xs))
                        .color(theme.text.muted)
                        .theme(theme.clone()),
                ),
            );
        }

        if let Some(sub) = self.subtitle {
            title_bar = title_bar.child(
                div()
                    .flex_shrink_0()
                    .child(Text::new(sub).xs().muted().nowrap().theme(theme.clone())),
            );
        }

        if !zoom_collapsed {
            if self.on_pin.is_some() {
                let pin_selected = self.pin_selected;
                let mut pin_btn = Button::icon_square("pin")
                    .id(SharedString::from(format!("{}-pin", self.id)))
                    .small()
                    .ghost()
                    .selected(pin_selected)
                    .disabled(self.disabled)
                    .tooltip(if pin_selected {
                        "Unpin parameters"
                    } else {
                        "Pin parameters"
                    })
                    .theme(theme.clone())
                    .density(density);
                if !pass_through && let Some(cb) = self.on_pin.take() {
                    pin_btn = pin_btn.on_click(move |w, cx| cb(w, cx));
                }
                title_bar = title_bar.child(div().flex_shrink_0().child(pin_btn));
            }
            for action in self.header_actions {
                title_bar = title_bar.child(div().flex_shrink_0().child(action));
            }
        }

        let mut card = div()
            .id(SharedString::from(format!("{}-card", self.id)))
            .w_full()
            .when(card_height.is_some(), |d| d.h_full())
            .p(px(med_pad))
            .gap(px(med_gap))
            .rounded(px(med_radius))
            .bg(to_hsla(theme.panel.bg))
            .border_1()
            .border_color(to_hsla(border_color))
            .shadow(elevation_shadows(&theme, Elevation::Dock))
            .flex()
            .flex_col()
            .when(self.disabled, |d| d.opacity(0.45))
            .when(pass_through, |d| d.cursor_pointer())
            .child(title_bar);

        if !pass_through {
            if let Some(click_cb) = self.on_click.take() {
                let double_click = double_click.clone();
                card = card
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2
                            && let Some(double_click) = double_click.clone()
                        {
                            double_click(w, cx);
                            return;
                        }
                        click_cb(w, cx);
                    });
            } else if let Some(double_click) = double_click {
                card = card
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            double_click(w, cx);
                        }
                    });
            } else {
                card = card
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
        }

        if !content_collapsed {
            let ctx = NodeFieldContext {
                node_id: &self.id,
                theme: &theme,
                popover_theme: &base_theme,
                density,
                label_width: scaled_label_width,
                connected_inputs: &self.sockets,
                driven_sources: &self.driven_sources,
                node_disabled: self.disabled,
                pass_through_clicks: pass_through,
                on_field_context_menu: self.on_field_context_menu.as_ref(),
                expose_sockets: &self.expose_sockets,
                exposed_sockets: &self.exposed_sockets,
                on_expose_socket: self.on_expose_socket.as_ref(),
            };

            let mut content_col = div()
                .w_full()
                .min_w_0()
                .when(card_height.is_some(), |d| {
                    d.flex_1().min_h_0().justify_between()
                })
                .px(px(med_pad))
                .py(px(med_pad))
                .flex()
                .flex_col()
                .gap(px(small_gap))
                .when(self.bypassed, |d| d.opacity(0.55));

            for item in self.items {
                if let Some(el) = item.render_with_ctx(&ctx) {
                    content_col = content_col.child(el);
                }
            }

            if let Some(footer_el) = self.footer {
                content_col = content_col.child(div().w_full().min_w_0().child(footer_el));
            }

            card = card.child(content_col);
        }

        let mut wrapper = div()
            .id(self.id.clone())
            .relative()
            .w(card_width)
            .when_some(card_height, |d, h| d.h(h))
            .when_some(card_min_width, |d, mw| d.min_w(mw))
            .when_some(card_max_width, |d, mw| d.max_w(mw))
            .child(card);

        if !zoom_collapsed && let Some(measure_cb) = self.on_measure {
            wrapper = wrapper.child(
                canvas(
                    move |bounds, _, cx| measure_cb(bounds.size, cx),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        }

        if pass_through {
            let mut shield = div()
                .id(SharedString::from(format!(
                    "{}-pass-through-shield",
                    self.id
                )))
                .absolute()
                .inset_0()
                .rounded(px(med_radius))
                .block_mouse_except_scroll()
                .cursor_pointer();

            if let Some(click_cb) = self.on_click.take() {
                shield = shield.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    cx.stop_propagation();
                    click_cb(w, cx);
                });
            } else {
                shield = shield.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }

            if let Some(secondary) = self.on_secondary_click.take() {
                shield = shield.on_mouse_down(MouseButton::Right, move |_, w, cx| {
                    cx.stop_propagation();
                    secondary(w, cx);
                });
            } else {
                shield = shield.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
            }

            wrapper = wrapper.child(shield);
        }

        // Under the output rail and socket overlay so those keep the click.
        if !pass_through
            && let Some(mode) = self.frame_resize
            && let Some(on_resize) = self.on_frame_resize.take()
        {
            for handle in mode.handles() {
                wrapper = wrapper.child(node_frame_resize_grip(*handle, on_resize.clone()));
            }
        }

        if show_rail && !pass_through && !self.disabled {
            let edge_group = SharedString::from(format!("{}-out-edge-grp", self.id));
            let tt_theme = theme.clone();
            let is_picking = self.flow_state == NodeFlowState::PickingOutput;
            let rail_hit_w = (OUTPUT_RAIL_HIT_WIDTH * z).max(4.0);
            let rail_bar_w = (OUTPUT_RAIL_BAR_WIDTH * z).max(1.5);
            let mut rail = div()
                .id(SharedString::from(format!("{}-output-rail", self.id)))
                .group(edge_group.clone())
                .absolute()
                .top(px(med_radius))
                .bottom(px(med_radius))
                .right(px(-rail_hit_w * 0.5))
                .w(px(rail_hit_w))
                .flex()
                .flex_row()
                .justify_center()
                .items_center()
                .block_mouse_except_scroll()
                .cursor_pointer()
                .tooltip(move |_, cx| {
                    Tooltip::new("Pull Socket")
                        .theme(tt_theme.clone())
                        .density(density)
                        .into_view(cx)
                })
                .child(
                    div()
                        .w(px(rail_bar_w))
                        .h_full()
                        .rounded_full()
                        .bg(to_hsla(if is_picking {
                            accent
                        } else {
                            Color::TRANSPARENT
                        }))
                        .group_hover(edge_group, move |s| s.bg(to_hsla(accent))),
                );

            if let Some(rail_cb) = self.on_output_rail_click {
                rail = rail.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    cx.stop_propagation();
                    rail_cb(w, cx);
                });
            }
            wrapper = wrapper.child(rail);
        }

        if self.show_socket_overlay && !self.sockets.is_empty() {
            let mut overlay = NodeSocketOverlay::attached(
                SharedString::from(format!("{}-overlay", self.id)),
                self.sockets,
            )
            .active_input(self.active_input)
            .active_output(self.active_output)
            .theme(theme)
            .density(density);

            if let Some(cb) = self.on_socket_click {
                overlay = overlay.on_socket_click(move |dir, k, w, cx| cb(dir, k, w, cx));
            }
            if let Some(cb) = self.on_socket_down {
                overlay = overlay.on_socket_down(move |dir, k, pos, w, cx| cb(dir, k, pos, w, cx));
            }
            if let Some(cb) = self.on_socket_up {
                overlay = overlay.on_socket_up(move |dir, k, w, cx| cb(dir, k, w, cx));
            }
            if let Some(cb) = self.on_socket_right_click {
                overlay = overlay.on_socket_right_click(move |dir, k, w, cx| cb(dir, k, w, cx));
            }

            wrapper = wrapper.child(overlay);
        }

        wrapper
    }
}

fn resolve_label_width(
    mode: NodeCardLabelWidth,
    window: &Window,
    theme: &Theme,
    items: &[NodeItem],
    card_width: f32,
    zoom: f32,
) -> Option<Pixels> {
    match mode {
        NodeCardLabelWidth::Fixed(width) => Some(width * zoom),
        NodeCardLabelWidth::Intrinsic => None,
        NodeCardLabelWidth::Auto => Some(px(auto_inline_label_width(
            window, theme, items, card_width, zoom,
        ))),
    }
}

fn auto_inline_label_width(
    window: &Window,
    theme: &Theme,
    items: &[NodeItem],
    card_width: f32,
    zoom: f32,
) -> f32 {
    let mut labels = Vec::new();
    for item in items {
        item.collect_inline_shared_labels(&mut labels);
    }
    let mut fitted = NODE_LABEL_WIDTH_MIN * zoom;
    for label in labels {
        fitted = fitted.max(measure_inline_label_width(window, theme, label.as_ref()));
    }
    clamp_auto_label_width(fitted, card_width, theme, zoom)
}

fn measure_inline_label_width(window: &Window, theme: &Theme, label: &str) -> f32 {
    let text: SharedString = label.to_owned().into();
    let font_size = px(theme.typography.size(TextSize::Xs));
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: UI_FONT_FAMILY.into(),
            weight: FontWeight::NORMAL,
            ..Default::default()
        },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(text, font_size, &[run], None);
    // Extra pixel keeps `.truncate()` from clipping the last glyph after rounding.
    shaped.width.as_f32().ceil() + 1.0
}

fn clamp_auto_label_width(fitted: f32, card_width: f32, theme: &Theme, zoom: f32) -> f32 {
    let min_w = NODE_LABEL_WIDTH_MIN * zoom;
    let pad = theme.frame.padding(FrameTier::Medium);
    let gap = theme.frame.gap(FrameTier::Small);
    let content = (card_width - 2.0 - pad * 4.0).max(min_w);
    let max_w = (content - gap - NODE_LABEL_CONTROL_MIN * zoom).max(min_w);
    fitted.max(min_w).min(max_w)
}

fn node_frame_resize_grip(handle: ScaleHandle, on_resize: FrameResizeCallback) -> gpui::Div {
    let edge = px(layout::MODAL_EDGE_GRIP);
    let top_edge = px(layout::MODAL_TOP_EDGE_GRIP);
    let top_corner = px(layout::MODAL_TOP_CORNER_GRIP);
    let corner = px(layout::MODAL_CORNER_GRIP);

    let grip = match handle {
        ScaleHandle::West => div().top_0().left_0().w(edge).h_full(),
        ScaleHandle::East => div().top_0().right_0().w(edge).h_full(),
        ScaleHandle::North => div().top_0().left_0().w_full().h(top_edge),
        ScaleHandle::South => div().bottom_0().left_0().w_full().h(edge),
        ScaleHandle::NorthWest => div().top_0().left_0().w(top_corner).h(top_corner),
        ScaleHandle::NorthEast => div().top_0().right_0().w(top_corner).h(top_corner),
        ScaleHandle::SouthWest => div().bottom_0().left_0().w(corner).h(corner),
        ScaleHandle::SouthEast => div().bottom_0().right_0().w(corner).h(corner),
    }
    .absolute()
    .cursor(handle.cursor());

    grip.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
        cx.stop_propagation();
        on_resize(handle, ev.position, window, cx);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_fields::NodeField;
    use crate::nodes::SocketTypeUi;

    #[test]
    fn node_card_default_metrics_scale_is_one() {
        let card = NodeCard::new("n", "Node");
        assert!((card.metrics_scale - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn node_card_defaults_and_output_rail_visibility() {
        let empty = NodeCard::new("n-empty", "Empty");
        assert_eq!(empty.width, px(240.0));
        assert_eq!(empty.label_width, NodeCardLabelWidth::Auto);
        assert_eq!(
            NodeCard::new("n-fixed", "Fixed")
                .label_width(Some(px(76.0)))
                .label_width,
            NodeCardLabelWidth::Fixed(px(76.0))
        );
        assert_eq!(
            NodeCard::new("n-intrinsic", "Intrinsic")
                .label_width(None)
                .label_width,
            NodeCardLabelWidth::Intrinsic
        );
        assert!(empty.show_socket_overlay);
        assert!(!empty.resolved_show_output_rail());
        assert!(!empty.clicks_pass_through);

        let with_out = NodeCard::new("n-out", "With Output").sockets(vec![SocketDefUi::output(
            "val",
            "Value",
            SocketTypeUi::Number,
        )]);
        assert!(with_out.resolved_show_output_rail());

        let rail_forced_off = with_out.show_output_rail(false);
        assert!(!rail_forced_off.resolved_show_output_rail());
    }

    #[test]
    fn node_card_border_color_tracks_flow_state_and_selection() {
        let theme = Theme::duckx_light();
        let idle = NodeCard::new("n1", "N1");
        assert_eq!(idle.resolve_border_color(&theme), theme.border);

        let selected = NodeCard::new("n1", "N1").selected(true);
        assert_eq!(selected.resolve_border_color(&theme), theme.accent);

        let wire = NodeCard::new("n1", "N1")
            .flow_state(NodeFlowState::WireSource(theme.node.socket.color));
        assert_eq!(wire.resolve_border_color(&theme), theme.node.socket.color);

        let err = NodeCard::new("n1", "N1").flow_state(NodeFlowState::Error);
        assert_eq!(err.resolve_border_color(&theme), theme.status.error);
    }

    #[test]
    fn node_card_collects_children_and_driven_sources() {
        let card = NodeCard::new("ex", "Example Node")
            .subtitle("Demo")
            .driven_source("scale", "Math.Out")
            .child(NodeField::int("count", 1, 0..=10))
            .optional_child(Some(NodeField::float("scale", 1.0, 0.0..=5.0)))
            .optional_child(None::<NodeItem>);

        assert_eq!(card.items.len(), 2);
        assert_eq!(
            card.driven_sources,
            vec![(SharedString::from("scale"), SharedString::from("Math.Out"))]
        );
    }

    #[test]
    fn node_card_fit_zoom_keeps_a_scale_below_the_canvas_floor() {
        let fitted = NodeCard::new("n", "Node").fit_zoom(0.04);
        assert!((fitted.zoom - 0.04).abs() < 1e-4);
        assert!(fitted.keep_body);
        assert!(fitted.zoom_floor <= fitted.zoom);

        let identity = NodeCard::new("n", "Node").fit_zoom(4.0);
        assert!((identity.zoom - 1.0).abs() < 1e-4);
        assert!(identity.keep_body);
    }

    #[test]
    fn node_card_pin_uses_the_card_callback() {
        let idle = NodeCard::new("n", "Node");
        assert!(idle.on_pin.is_none());
        assert!(!idle.pin_selected);

        let pinned = NodeCard::new("n", "Node").on_pin(true, |_, _| {});
        assert!(pinned.on_pin.is_some());
        assert!(pinned.pin_selected);
    }

    #[test]
    fn node_card_frame_resize_stores_mode() {
        let fresh = NodeCard::new("n", "Node");
        assert!(fresh.on_frame_resize.is_none());
        assert!(fresh.frame_resize.is_none());

        let width =
            NodeCard::new("n", "Node").on_frame_resize(NodeFrameResize::Width, |_, _, _, _| {});
        assert!(width.on_frame_resize.is_some());
        assert_eq!(width.frame_resize, Some(NodeFrameResize::Width));

        let both =
            NodeCard::new("n", "Node").on_frame_resize(NodeFrameResize::Both, |_, _, _, _| {});
        assert!(both.on_frame_resize.is_some());
        assert_eq!(both.frame_resize, Some(NodeFrameResize::Both));
    }

    #[test]
    fn node_card_collects_long_inline_labels_and_skips_stacked() {
        let items = [
            NodeItem::from(
                NodeField::dropdown("weights", vec![], None).label("PBRFusion4 Weights"),
            ),
            NodeItem::from(
                NodeField::float("sigma", 50.0, 1.0..=200.0).label("Bilateral Sigma Color"),
            ),
            NodeItem::from(NodeField::vec2("offset", [0.0, 0.0], -1.0..=1.0).label("Offset")),
            NodeItem::from(
                NodeField::int("hidden", 1, 0..=2)
                    .label("Hidden Label")
                    .visible(false),
            ),
        ];
        let mut labels = Vec::new();
        for item in &items {
            item.collect_inline_shared_labels(&mut labels);
        }
        assert_eq!(
            labels,
            vec![
                SharedString::from("PBRFusion4 Weights"),
                SharedString::from("Bilateral Sigma Color"),
            ]
        );
    }

    #[test]
    fn auto_label_width_keeps_floor_and_leaves_room_for_controls() {
        let theme = Theme::duckx_light();
        assert_eq!(clamp_auto_label_width(40.0, 240.0, &theme, 1.0), 76.0);
        let wide = clamp_auto_label_width(130.0, 240.0, &theme, 1.0);
        assert!(wide >= 130.0);
        let narrow = clamp_auto_label_width(180.0, 180.0, &theme, 1.0);
        assert!(narrow < 180.0);
        assert!(narrow >= 76.0);
    }
}
