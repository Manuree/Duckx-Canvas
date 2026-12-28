//! Canvas Color Palette card: theme-driven GPUI rendering and stage-local hit-testing.
//!
//! Core-agnostic view model for `CanvasShape.color_palette`.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, FontWeight, Pixels, Point, SharedString, Styled, div, point, px, size,
};
use gpui_duckx_primitives::{Icon, elevation_shadows, to_hsla};
use gpui_duckx_theme::{Color, Elevation, Theme, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

/// One color swatch view model inside [`CanvasColorPalette`].
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasPaletteSwatch {
    pub id: u64,
    pub name: SharedString,
    pub hex: SharedString,
    pub color: Color,
    pub text_color: Color,
}

/// Core-agnostic view model for a Color Palette card on `CanvasStage`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasColorPalette {
    pub title: SharedString,
    pub swatches: Vec<CanvasPaletteSwatch>,
    pub zoom: f32,
    pub padding: f32,
    pub swatch_gap: f32,
    pub swatch_width: f32,
    pub swatch_height: f32,
    pub header_height: f32,
    pub swatch_corner_radius: f32,
    pub title_font_size: f32,
    pub label_font_size: f32,
    pub hovered_swatch_id: Option<u64>,
    pub copied_swatch_id: Option<u64>,
    pub editing_title: bool,
    pub editing_swatch_name: Option<u64>,
    pub selected: bool,
    pub hovered_add_button: bool,
}

/// Semantic hit target inside a Color Palette card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPaletteHitZone {
    HeaderTitle,
    AddSwatch,
    SwatchLabel(u64),
    Swatch(u64),
    Card,
}

/// Stage-local hit-test rects for one swatch inside [`ColorPaletteLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSwatchLayout {
    pub swatch_id: u64,
    pub index: usize,
    pub bounds: Bounds<Pixels>,
    pub label_bounds: Bounds<Pixels>,
}

/// Stage-local hit-test geometry for a [`CanvasColorPalette`].
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPaletteLayout {
    pub card_bounds: Bounds<Pixels>,
    pub title_bounds: Bounds<Pixels>,
    pub add_button_bounds: Bounds<Pixels>,
    pub swatches: Vec<PaletteSwatchLayout>,
}

impl ColorPaletteLayout {
    /// Computes stage-local layout rectangles from card origin `(x, y)` and `zoom`.
    pub fn compute(
        origin_x: f32,
        origin_y: f32,
        card_w: f32,
        card_h: f32,
        palette: &CanvasColorPalette,
    ) -> Self {
        let z = palette.zoom.max(0.05);
        let pad = palette.padding * z;
        let gap = palette.swatch_gap * z;
        let sw = palette.swatch_width * z;
        let sh = palette.swatch_height * z;
        let hh = palette.header_height * z;

        let card_bounds = Bounds {
            origin: point(px(origin_x), px(origin_y)),
            size: size(px(card_w), px(card_h)),
        };

        let add_size = (18.0 * z).min(hh.max(14.0));
        let add_button_bounds = Bounds {
            origin: point(
                px(origin_x + card_w - pad - add_size),
                px(origin_y + pad + (hh - 4.0 * z - add_size).max(0.0) * 0.5),
            ),
            size: size(px(add_size), px(add_size)),
        };

        let title_bounds = Bounds {
            origin: point(px(origin_x + pad), px(origin_y + pad)),
            size: size(
                px((card_w - pad * 2.0 - add_size - 6.0 * z).max(40.0)),
                px((hh - 4.0 * z).max(18.0)),
            ),
        };

        let mut swatches = Vec::with_capacity(palette.swatches.len());
        let swatch_y = origin_y + pad + hh;
        let label_h = (palette.label_font_size * 1.5 + 6.0) * z;
        for (index, swatch) in palette.swatches.iter().enumerate() {
            let sx = origin_x + pad + index as f32 * (sw + gap);
            let bounds = Bounds {
                origin: point(px(sx), px(swatch_y)),
                size: size(px(sw), px(sh)),
            };
            let label_bounds = Bounds {
                origin: point(px(sx), px(swatch_y + sh - label_h)),
                size: size(px(sw), px(label_h)),
            };
            swatches.push(PaletteSwatchLayout {
                swatch_id: swatch.id,
                index,
                bounds,
                label_bounds,
            });
        }

        Self {
            card_bounds,
            title_bounds,
            add_button_bounds,
            swatches,
        }
    }

    /// Hit-tests a stage-local point against the card zones.
    pub fn hit_test(&self, pt: Point<Pixels>, show_add: bool) -> Option<ColorPaletteHitZone> {
        if !self.card_bounds.contains(&pt) {
            return None;
        }
        if show_add && self.add_button_bounds.contains(&pt) {
            return Some(ColorPaletteHitZone::AddSwatch);
        }
        for s in &self.swatches {
            if s.label_bounds.contains(&pt) {
                return Some(ColorPaletteHitZone::SwatchLabel(s.swatch_id));
            }
            if s.bounds.contains(&pt) {
                return Some(ColorPaletteHitZone::Swatch(s.swatch_id));
            }
        }
        if self.title_bounds.contains(&pt) {
            return Some(ColorPaletteHitZone::HeaderTitle);
        }
        Some(ColorPaletteHitZone::Card)
    }
}

/// Renders a Color Palette card onto the canvas stage.
pub fn render_canvas_color_palette(
    shape: &CanvasShape,
    palette: &CanvasColorPalette,
    theme: &Theme,
) -> AnyElement {
    let z = palette.zoom.max(0.05);
    let pad = palette.padding * z;
    let gap = palette.swatch_gap * z;
    let sw = palette.swatch_width * z;
    let hh = palette.header_height * z;
    let scaled_theme = theme.scaled(z);
    let outer_r = shape.corner_radius;
    let swatch_r = palette.swatch_corner_radius * z;
    let border_inset = 1.0_f32;
    let inner_pad = (pad - border_inset).max(0.0);
    let card_w = f32::from(shape.size.width);
    let inner_w = (card_w - 2.0 * border_inset - 2.0 * inner_pad).max(0.0);
    let n = palette.swatches.len();
    let natural_swatches_w = if n > 0 {
        n as f32 * sw + (n - 1) as f32 * gap
    } else {
        0.0
    };
    let fill_swatches = n > 0 && natural_swatches_w >= (inner_w - 0.5).max(0.0);
    let sh = palette.swatch_height * z;

    let card_bg = theme.panel.bg;
    let card_border = if palette.selected {
        theme.accent
    } else {
        theme.border
    };
    let shadows = elevation_shadows(&scaled_theme, Elevation::Dock);

    let show_add = palette.selected;

    let mut header = div()
        .w_full()
        .h(px(hh))
        .pb(px(4.0 * z))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0 * z));

    if !palette.editing_title {
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(UI_FONT_FAMILY)
                .text_size(px(palette.title_font_size * z))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(theme.text.primary))
                .child(palette.title.clone()),
        );
    } else {
        header = header.child(div().flex_1());
    }

    if show_add && palette.swatches.len() < 16 {
        let btn_size = (18.0 * z).min(hh.max(14.0));
        let btn_bg = if palette.hovered_add_button {
            to_hsla(
                theme
                    .button
                    .hover_bg
                    .with_alpha(theme.button.hover_bg_opacity),
            )
        } else {
            to_hsla(Color::TRANSPARENT)
        };
        header = header.child(
            div()
                .w(px(btn_size))
                .h(px(btn_size))
                .flex_shrink_0()
                .rounded(px(5.0 * z))
                .bg(btn_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("plus")
                        .size(px((11.0 * z).max(9.0)))
                        .color(theme.text.secondary),
                ),
        );
    }

    let mut swatches_row = div()
        .w_full()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_row()
        .items_stretch()
        .gap(px(gap));

    let mut hovered_tooltip: Option<(usize, &CanvasPaletteSwatch)> = None;

    for (idx, swatch) in palette.swatches.iter().enumerate() {
        let is_hovered = palette.hovered_swatch_id == Some(swatch.id);
        let is_copied = palette.copied_swatch_id == Some(swatch.id);
        let is_editing_name = palette.editing_swatch_name == Some(swatch.id);

        if is_hovered && !is_editing_name {
            hovered_tooltip = Some((idx, swatch));
        }

        let label_text: SharedString = if is_copied {
            "Copied!".into()
        } else if is_hovered {
            swatch.hex.clone()
        } else {
            swatch.name.clone()
        };

        let border_col = if is_hovered {
            to_hsla(theme.accent)
        } else {
            to_hsla(Color::rgba8(0, 0, 0, 0.10))
        };

        let mut swatch_el = div()
            .h_full()
            .when(fill_swatches, |el| el.flex_1().min_w_0())
            .when(!fill_swatches, |el| el.w(px(sw)).flex_shrink_0())
            .rounded(px(swatch_r))
            .bg(to_hsla(swatch.color))
            .border(px(if is_hovered { 1.5 } else { 1.0 }))
            .border_color(border_col)
            .flex()
            .flex_col()
            .justify_end()
            .overflow_hidden();

        if !is_editing_name {
            swatch_el = swatch_el.child(
                div()
                    .w_full()
                    .px(px(3.0 * z))
                    .pb(px(5.0 * z))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(UI_FONT_FAMILY)
                    .text_size(px(if is_hovered {
                        palette.label_font_size * 0.9 * z
                    } else {
                        palette.label_font_size * z
                    }))
                    .font_weight(if is_hovered || is_copied {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(to_hsla(swatch.text_color))
                    .child(label_text),
            );
        }

        swatches_row = swatches_row.child(swatch_el);
    }

    let card = div()
        .w(shape.size.width)
        .h(shape.size.height)
        .p(px(inner_pad))
        .rounded(outer_r)
        .bg(to_hsla(card_bg))
        .border_1()
        .border_color(to_hsla(card_border))
        .shadow(shadows)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .child(swatches_row);

    let mut wrapper = div()
        .id(SharedString::from(format!("canvas-palette-{}", shape.id)))
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .child(card);

    if let Some((idx, swatch)) = hovered_tooltip {
        let swatch_center_x = pad + idx as f32 * (sw + gap) + sw * 0.5;
        let tip_y = pad + hh + sh + 6.0;
        let tip_text = format!("{}  •  {}", swatch.name, swatch.hex);
        let tip_bg = theme.panel.bg;
        let tip_border = theme.border;
        let tip_shadows = elevation_shadows(theme, Elevation::Dock);

        wrapper = wrapper.child(
            div()
                .absolute()
                .left(px((swatch_center_x - 80.0).max(0.0)))
                .top(px(tip_y))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(to_hsla(tip_bg))
                .border_1()
                .border_color(to_hsla(tip_border))
                .shadow(tip_shadows)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(10.0))
                        .h(px(10.0))
                        .rounded(px(3.0))
                        .bg(to_hsla(swatch.color))
                        .border_1()
                        .border_color(to_hsla(Color::rgba8(0, 0, 0, 0.15))),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .font_family(UI_FONT_FAMILY)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(theme.text.primary))
                        .child(tip_text),
                ),
        );
    }

    wrapper.into_any_element()
}
