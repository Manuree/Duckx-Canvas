//! Composable [`NodeCard`] container (`FrameTier::Medium` body, `FrameTier::Small` title bar,
//! optional border-centered `get_socket()` output rail aligned with `SocketStack`, and automatic
//! [`NodeSocketOverlay::attached`] + `driven` propagation for [`NodeItem`] children).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, CursorStyle, IntoElement, MouseButton, ParentElement, Pixels, Point,
    RenderOnce, SharedString, Styled, Window, div, px,
};
use gpui_duckx_primitives::{
    Button, Icon, Text, Tooltip, elevation_shadows, resolve_theme, to_hsla,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme};

use crate::node_fields::{NodeFieldContext, NodeItem};
use crate::nodes::{NodeSocketOverlay, SocketDefUi, SocketDirectionUi};

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type BoolCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type PointCallback = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type OverlaySocketCallback = Rc<dyn Fn(SocketDirectionUi, SharedString, &mut Window, &mut App)>;
type OverlaySocketPointCallback =
    Rc<dyn Fn(SocketDirectionUi, SharedString, Point<Pixels>, &mut Window, &mut App)>;

const OUTPUT_RAIL_HIT_WIDTH: f32 = 10.0;
const OUTPUT_RAIL_BAR_WIDTH: f32 = 3.0;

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
    label_width: Option<Pixels>,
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
    items: Vec<NodeItem>,
    footer: Option<AnyElement>,
    on_click: Option<ActionCallback>,
    on_header_drag_start: Option<PointCallback>,
    on_collapse_toggle: Option<BoolCallback>,
    on_output_rail_click: Option<ActionCallback>,
    on_socket_click: Option<OverlaySocketCallback>,
    on_socket_down: Option<OverlaySocketPointCallback>,
    on_socket_up: Option<OverlaySocketCallback>,
    on_socket_right_click: Option<OverlaySocketCallback>,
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
            label_width: Some(px(76.0)),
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
            items: Vec::new(),
            footer: None,
            on_click: None,
            on_header_drag_start: None,
            on_collapse_toggle: None,
            on_output_rail_click: None,
            on_socket_click: None,
            on_socket_down: None,
            on_socket_up: None,
            on_socket_right_click: None,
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

    pub fn label_width(mut self, width: Option<Pixels>) -> Self {
        self.label_width = width;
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
    fn render(mut self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme.take(), self.density);
        let sizes = density.sizes();
        let med_pad = theme.frame.padding(FrameTier::Medium);
        let med_gap = theme.frame.gap(FrameTier::Medium);
        let med_radius = theme.frame.radius(FrameTier::Medium);
        let small_gap = theme.frame.gap(FrameTier::Small);
        let small_radius = theme.frame.radius(FrameTier::Small);
        let border_color = self.resolve_border_color(&theme);
        let show_rail = self.resolved_show_output_rail();
        let pass_through = self.flow_state == NodeFlowState::TargetCandidate;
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

        if let Some(drag_cb) = self.on_header_drag_start.clone()
            && !pass_through
        {
            title_bar = title_bar.on_mouse_down(MouseButton::Left, move |ev, w, cx| {
                cx.stop_propagation();
                drag_cb(ev.position, w, cx);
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

        if self.on_collapse_toggle.is_some() || self.collapsed {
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

        for action in self.header_actions {
            title_bar = title_bar.child(div().flex_shrink_0().child(action));
        }

        let mut card = div()
            .id(SharedString::from(format!("{}-card", self.id)))
            .w_full()
            .when(self.height.is_some(), |d| d.h_full())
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
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(title_bar);

        if let Some(click_cb) = self.on_click {
            card = card.on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                click_cb(w, cx);
            });
        } else {
            card = card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        }

        if !self.collapsed {
            let ctx = NodeFieldContext {
                node_id: &self.id,
                theme: &theme,
                density,
                label_width: self.label_width,
                connected_inputs: &self.sockets,
                driven_sources: &self.driven_sources,
                node_disabled: self.disabled,
                pass_through_clicks: pass_through,
            };

            let mut content_col = div()
                .w_full()
                .min_w_0()
                .when(self.height.is_some(), |d| {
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
            .w(self.width)
            .when_some(self.height, |d, h| d.h(h))
            .when_some(self.min_width, |d, mw| d.min_w(mw))
            .when_some(self.max_width, |d, mw| d.max_w(mw))
            .child(card);

        if show_rail && !pass_through && !self.disabled {
            let edge_group = SharedString::from(format!("{}-out-edge-grp", self.id));
            let tt_theme = theme.clone();
            let is_picking = self.flow_state == NodeFlowState::PickingOutput;
            let mut rail = div()
                .id(SharedString::from(format!("{}-output-rail", self.id)))
                .group(edge_group.clone())
                .absolute()
                .top(px(med_radius))
                .bottom(px(med_radius))
                .right(px(-OUTPUT_RAIL_HIT_WIDTH * 0.5))
                .w(px(OUTPUT_RAIL_HIT_WIDTH))
                .flex()
                .flex_row()
                .justify_center()
                .items_center()
                .block_mouse_except_scroll()
                .cursor_pointer()
                .tooltip(move |_, cx| {
                    Tooltip::new("get_socket()")
                        .theme(tt_theme.clone())
                        .density(density)
                        .into_view(cx)
                })
                .child(
                    div()
                        .w(px(OUTPUT_RAIL_BAR_WIDTH))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_fields::NodeField;
    use crate::nodes::SocketTypeUi;

    #[test]
    fn node_card_defaults_and_output_rail_visibility() {
        let empty = NodeCard::new("n-empty", "Empty");
        assert_eq!(empty.width, px(240.0));
        assert_eq!(empty.label_width, Some(px(76.0)));
        assert!(empty.show_socket_overlay);
        assert!(!empty.resolved_show_output_rail());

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
}
