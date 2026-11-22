//! Device viewport frame & simulated infinite-canvas dot-grid backdrop (ARCHITECTURE.md §4.1).

use gpui::prelude::*;
use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, canvas, div, fill,
    point, px, size,
};
use gpui_duckx::{
    Badge, Density, Elevation, Frame, FrameTier, Row, SurfaceKind, Text, Theme, to_hsla,
};

use crate::state::DeviceMode;

/// Wraps the active story in either a full Desktop viewport or a simulated Tablet/Phone bezel.
#[derive(IntoElement)]
pub struct DeviceFrame {
    mode: DeviceMode,
    theme: Theme,
    density: Density,
    scrollable: bool,
    children: Vec<AnyElement>,
}

impl DeviceFrame {
    pub fn new(mode: DeviceMode, theme: Theme, density: Density) -> Self {
        Self {
            mode,
            theme,
            density,
            scrollable: true,
            children: Vec::new(),
        }
    }

    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

/// Paints subtle workspace grid dots onto the simulated infinite canvas surface.
fn canvas_grid_backdrop(theme: &Theme) -> impl IntoElement {
    let dot_color = to_hsla(theme.canvas.grid);
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let step = 24.0_f32;
            let start_x = bounds.left().as_f32();
            let start_y = bounds.top().as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let mut y = 12.0_f32;
            while y < h {
                let mut x = 12.0_f32;
                while x < w {
                    window.paint_quad(fill(
                        gpui::Bounds::new(
                            point(px(start_x + x), px(start_y + y)),
                            size(px(2.0), px(2.0)),
                        ),
                        dot_color,
                    ));
                    x += step;
                }
                y += step;
            }
        },
    )
    .size_full()
}

impl RenderOnce for DeviceFrame {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = &self.theme;
        let is_sim = self.mode.frame_size().is_some();
        let board_radius = px(theme.frame.radius(if is_sim {
            FrameTier::Medium
        } else {
            FrameTier::Large
        }));
        let stage_pad = px(theme.frame.large.padding);

        let inner_content = if self.scrollable {
            div()
                .id("story-stage-scroll")
                .relative()
                .size_full()
                .overflow_y_scroll()
                .p(stage_pad)
                .flex()
                .flex_col()
                .gap(stage_pad)
                .children(self.children)
                .into_any_element()
        } else {
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .children(self.children)
                .into_any_element()
        };

        let board = div()
            .relative()
            .size_full()
            .rounded(board_radius)
            .bg(to_hsla(theme.canvas.bg))
            .border_1()
            .border_color(to_hsla(theme.border))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(canvas_grid_backdrop(theme)),
            )
            .child(inner_content);

        match self.mode.frame_size() {
            None => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(board)
                .into_any_element(),
            Some((w, h)) => {
                let header = Frame::medium()
                    .transparent()
                    .row()
                    .align_center()
                    .justify_between()
                    .fill_width()
                    .theme(theme.clone())
                    .density(self.density)
                    .child(
                        Row::new()
                            .gap_medium()
                            .theme(theme.clone())
                            .child(
                                Text::new(format!("{} Simulator", self.mode.label()))
                                    .sm()
                                    .semibold()
                                    .secondary()
                                    .theme(theme.clone()),
                            )
                            .child(
                                Text::new(format!("{w:.0} × {h:.0}"))
                                    .xs()
                                    .mono()
                                    .muted()
                                    .theme(theme.clone()),
                            ),
                    )
                    .child(
                        Badge::new(format!("Density: {}", self.density.label()))
                            .filled(true)
                            .theme(theme.clone())
                            .density(self.density),
                    );

                let bezel = Frame::large()
                    .surface(SurfaceKind::Panel)
                    .elevation(Elevation::Modal)
                    .width(px(w))
                    .height(px(h))
                    .max_w_full()
                    .max_h_full()
                    .theme(theme.clone())
                    .density(self.density)
                    .child(header)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .child(board),
                    );

                div()
                    .id("device-sim-outer")
                    .flex_1()
                    .h_full()
                    .overflow_scroll()
                    .p(stage_pad)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(to_hsla(theme.canvas.bg.mix(theme.panel.bg, 0.4)))
                    .child(bezel)
                    .into_any_element()
            }
        }
    }
}
