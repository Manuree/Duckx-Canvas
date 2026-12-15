//! Flow connector chrome: port dots, pointer pins, and the midpoint label chip.

use gpui::{
    App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, div, point,
    px,
};
use gpui_duckx_primitives::to_hsla;
use gpui_duckx_theme::{Density, Theme};

use crate::selection::CanvasHandle;

/// Attachment dots shown while hovering or dragging a flow end.
#[derive(Clone, Debug, IntoElement)]
pub struct FlowPortDots {
    points: Vec<gpui::Point<Pixels>>,
    theme: Option<Theme>,
}

impl FlowPortDots {
    pub fn new(points: impl IntoIterator<Item = gpui::Point<Pixels>>) -> Self {
        Self {
            points: points.into_iter().collect(),
            theme: None,
        }
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }
}

impl RenderOnce for FlowPortDots {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme;
        div().children(self.points.into_iter().map(move |at| {
            let mut handle = CanvasHandle::circle().size(px(8.0));
            if let Some(theme) = theme.clone() {
                handle = handle.theme(theme);
            }
            div()
                .absolute()
                .left(at.x - px(4.0))
                .top(at.y - px(4.0))
                .child(handle)
        }))
    }
}

/// Numbered ring drawn on the object a flow points into.
#[derive(Clone, Debug, IntoElement)]
pub struct FlowPointerPin {
    index: usize,
    selected: bool,
    hovered: bool,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl FlowPointerPin {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            selected: false,
            hovered: false,
            theme: None,
            density: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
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
}

impl RenderOnce for FlowPointerPin {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme.clone().unwrap_or_else(Theme::duckx_light);
        let radius = (theme.frame.radius_min + 2.0).max(6.0);
        let border = if self.selected || self.hovered {
            theme.accent
        } else {
            theme.handle.handle_border
        };
        div()
            .w(px(radius * 2.0))
            .h(px(radius * 2.0))
            .rounded(px(radius))
            .bg(to_hsla(theme.toolbar_bg))
            .border_1()
            .border_color(to_hsla(border))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(to_hsla(theme.text.primary))
            .child(self.index.to_string())
    }
}

/// Relationship label sitting on the middle of a flow curve.
#[derive(Clone, Debug, IntoElement)]
pub struct FlowLabelChip {
    label: SharedString,
    theme: Option<Theme>,
}

impl FlowLabelChip {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            theme: None,
        }
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }
}

impl RenderOnce for FlowLabelChip {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = self.theme.unwrap_or_else(Theme::duckx_light);
        let radius = theme.frame.radius_min.max(4.0);
        div()
            .px(px(6.0))
            .h(px(18.0))
            .rounded(px(radius))
            .bg(to_hsla(theme.toolbar_bg))
            .border_1()
            .border_color(to_hsla(theme.border))
            .flex()
            .items_center()
            .text_xs()
            .text_color(to_hsla(theme.text.primary))
            .child(self.label)
    }
}

/// Screen position helper so callers can place a [`FlowPointerPin`] on a world point.
pub fn flow_pin_origin(at: gpui::Point<Pixels>, radius: Pixels) -> gpui::Point<Pixels> {
    point(at.x - radius, at.y - radius)
}
