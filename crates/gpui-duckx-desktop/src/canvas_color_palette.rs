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
    pub hovered_swatch_label_id: Option<u64>,
    pub copied_swatch_id: Option<u64>,
    pub editing_title: bool,
    pub editing_swatch_name: Option<u64>,
    pub selected: bool,
    pub hovered_add_button: bool,
    pub reorder_mode: bool,
    pub dragging_swatch_id: Option<u64>,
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
        let label_h = ((palette.label_font_size * 1.8 + 8.0) * z).min(sh * 0.34);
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

    /// Returns the swatch insertion index `[0..=swatches.len()]` corresponding to `screen_x`.
    pub fn drop_index(&self, screen_x: Pixels) -> usize {
        for slot in &self.swatches {
            let mid_x = slot.bounds.origin.x + slot.bounds.size.width * 0.5;
            if screen_x < mid_x {
                return slot.index;
            }
        }
        self.swatches.len()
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
        let is_label_hovered = palette.hovered_swatch_label_id == Some(swatch.id);
        let is_copied = palette.copied_swatch_id == Some(swatch.id);
        let is_editing_name = palette.editing_swatch_name == Some(swatch.id);
        let is_dragging = palette.dragging_swatch_id == Some(swatch.id);

        if is_hovered
            && !palette.reorder_mode
            && palette.dragging_swatch_id.is_none()
            && !is_editing_name
        {
            hovered_tooltip = Some((idx, swatch));
        }

        let label_text: SharedString = if is_copied && !palette.reorder_mode {
            "Copied!".into()
        } else if is_hovered && !is_label_hovered && !palette.reorder_mode {
            swatch.hex.clone()
        } else {
            swatch.name.clone()
        };

        let border_col = if is_dragging || is_hovered {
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
            .border(px(if is_dragging {
                2.0
            } else if is_hovered {
                1.5
            } else {
                1.0
            }))
            .border_color(border_col)
            .when(is_dragging, |el| el.opacity(0.92))
            .flex()
            .flex_col()
            .when(palette.reorder_mode, |el| el.justify_between())
            .when(!palette.reorder_mode, |el| el.justify_end())
            .overflow_hidden();

        if palette.reorder_mode {
            swatch_el = swatch_el.child(
                div()
                    .w_full()
                    .pt(px(4.0 * z))
                    .flex()
                    .justify_center()
                    .child(
                        Icon::new("grip-horizontal")
                            .size(px((11.0 * z).max(8.0)))
                            .color(swatch.text_color.with_alpha(
                                if is_dragging || is_hovered {
                                    0.92
                                } else {
                                    0.55
                                },
                            )),
                    ),
            );
        }

        if !is_editing_name {
            let show_hex = is_hovered && !is_label_hovered && !palette.reorder_mode;
            swatch_el = swatch_el.child(
                div()
                    .mx(px(2.0 * z))
                    .mb(px(3.0 * z))
                    .px(px(2.0 * z))
                    .py(px(1.5 * z))
                    .rounded(px(3.0 * z))
                    .when(is_label_hovered && !palette.reorder_mode, |el| {
                        el.bg(to_hsla(swatch.text_color.with_alpha(0.18)))
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(UI_FONT_FAMILY)
                    .text_size(px(if show_hex {
                        palette.label_font_size * 0.9 * z
                    } else {
                        palette.label_font_size * z
                    }))
                    .font_weight(if show_hex || (is_copied && !palette.reorder_mode) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_palette() -> CanvasColorPalette {
        CanvasColorPalette {
            title: "Palette".into(),
            swatches: (1..=3)
                .map(|id| CanvasPaletteSwatch {
                    id,
                    name: format!("Color {id}").into(),
                    hex: "#FFFFFF".into(),
                    color: Color::WHITE,
                    text_color: Color::BLACK,
                })
                .collect(),
            zoom: 1.0,
            padding: 10.0,
            swatch_gap: 5.0,
            swatch_width: 52.0,
            swatch_height: 102.0,
            header_height: 28.0,
            swatch_corner_radius: 6.0,
            title_font_size: 14.0,
            label_font_size: 10.0,
            hovered_swatch_id: None,
            hovered_swatch_label_id: None,
            copied_swatch_id: None,
            editing_title: false,
            editing_swatch_name: None,
            selected: true,
            hovered_add_button: false,
            reorder_mode: false,
            dragging_swatch_id: None,
        }
    }

    #[test]
    fn layout_hit_test_and_drop_index() {
        let pal = sample_palette();
        let layout = ColorPaletteLayout::compute(0.0, 0.0, 186.0, 150.0, &pal);
        assert_eq!(layout.swatches.len(), 3);

        let s0 = &layout.swatches[0];
        let s1 = &layout.swatches[1];
        let s2 = &layout.swatches[2];

        // Upper swatch hits Swatch, lower label hits SwatchLabel.
        assert_eq!(
            layout.hit_test(point(s0.bounds.origin.x + px(10.0), s0.bounds.origin.y + px(10.0)), true),
            Some(ColorPaletteHitZone::Swatch(1))
        );
        assert_eq!(
            layout.hit_test(
                point(s0.label_bounds.origin.x + px(10.0), s0.label_bounds.origin.y + px(10.0)),
                true
            ),
            Some(ColorPaletteHitZone::SwatchLabel(1))
        );

        // drop_index partitions across swatch midpoints.
        assert_eq!(layout.drop_index(s0.bounds.origin.x + px(4.0)), 0);
        assert_eq!(layout.drop_index(s1.bounds.origin.x + px(4.0)), 1);
        assert_eq!(layout.drop_index(s2.bounds.origin.x + px(4.0)), 2);
        assert_eq!(layout.drop_index(s2.bounds.origin.x + s2.bounds.size.width + px(2.0)), 3);
    }
}
