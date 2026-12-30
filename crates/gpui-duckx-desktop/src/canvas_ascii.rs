//! Canvas Ascii Artboard card: custom-painted monospaced cell grid, title bar,
//! edit-mode cell highlight, marquee selection, and typing caret.
//!
//! Core-agnostic view model for `CanvasShape.ascii_artboard`.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, BorderStyle, Bounds, ContentMask, CursorStyle, Edges, Font, FontFeatures,
    FontStyle, FontWeight, Pixels, Point, ShapedLine, SharedString, Styled, TextAlign, TextRun,
    canvas, div, fill, point, px, quad, size,
};
use gpui_duckx_primitives::{Icon, elevation_shadows, to_hsla};
use gpui_duckx_theme::{Appearance, Color, Elevation, FrameTier, MONO_FONT_FAMILY, Theme, UI_FONT_FAMILY};

use crate::canvas::CanvasShape;

/// Resize handle on a selected scene layer inside an Ascii Artboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsciiLayerHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl AsciiLayerHandle {
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    /// Directional resize cursor matching this handle's drag axis.
    pub fn cursor(self) -> CursorStyle {
        match self {
            Self::TopLeft | Self::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            Self::TopRight | Self::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
            Self::Top | Self::Bottom => CursorStyle::ResizeUpDown,
            Self::Left | Self::Right => CursorStyle::ResizeLeftRight,
        }
    }
}

/// Core-agnostic view model for an Ascii Artboard card on [`CanvasStage`](crate::canvas::CanvasStage).
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasAsciiArtboard {
    pub title: SharedString,
    pub grid_width: usize,
    pub grid_height: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub cells: Arc<Vec<char>>,
    pub font_size: f32,
    pub header_height: f32,
    pub border_width: f32,
    pub corner_radius: f32,
    pub bg: Color,
    pub border: Color,
    pub header_bg: Color,
    pub text_color: Color,
    pub muted_color: Color,
    pub grid_color: Color,
    pub show_grid: bool,
    pub zoom: f32,
    pub is_selected: bool,
    pub edit_mode: bool,
    pub pan_cursor: bool,
    pub hover_cell: Option<(usize, usize)>,
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub text_cursor: Option<(usize, usize)>,
    pub editing_title: bool,
    pub selected_layer_bounds: Option<((usize, usize), (usize, usize))>,
    pub selected_layer_locked: bool,
}

/// Semantic hit target inside an Ascii Artboard card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsciiHitZone {
    Header,
    GridCell(usize, usize),
}

/// Stage-local geometry of an Ascii Artboard card's header, title, and cell grid.
#[derive(Clone, Debug, PartialEq)]
pub struct AsciiArtboardLayout {
    pub card_bounds: Bounds<Pixels>,
    pub header_bounds: Bounds<Pixels>,
    pub title_bounds: Bounds<Pixels>,
    pub body_bounds: Bounds<Pixels>,
    pub cell_width: Pixels,
    pub cell_height: Pixels,
    pub grid_width: usize,
    pub grid_height: usize,
}

fn ascii_frame_padding(header_height: f32) -> f32 {
    (4.0 * (header_height / 28.0)).clamp(1.0, 64.0)
}

impl AsciiArtboardLayout {
    /// Computes stage-local hit rects from a [`CanvasAsciiArtboard`] view model.
    pub fn from_view(card_bounds: Bounds<Pixels>, ascii: &CanvasAsciiArtboard) -> Self {
        let z = ascii.zoom.max(0.05);
        let scale = (ascii.header_height / 28.0).clamp(0.25, 8.0);
        let outer_b = px(1.0);
        let inner_b = px(1.0);
        let pad = px(ascii_frame_padding(ascii.header_height) * z);
        let header_h = px(ascii.header_height * z);
        let cell_w = px(ascii.cell_width.max(1.0) * z);
        let cell_h = px(ascii.cell_height.max(1.0) * z);

        let inner_x = card_bounds.origin.x + outer_b + pad;
        let inner_y = card_bounds.origin.y + outer_b + pad;
        let inner_w = (card_bounds.size.width - (outer_b + pad) * 2.0).max(px(0.0));
        let header_bounds = Bounds {
            origin: point(inner_x, inner_y),
            size: size(inner_w, header_h),
        };
        let pad_x = px(8.0 * scale * z);
        let icon_w = px((12.0 * scale).clamp(4.0, 48.0) * z);
        let gap = px(4.0 * scale * z);
        let title_left = inner_x + pad_x + icon_w + gap;
        let title_w = (inner_x + inner_w - pad_x - title_left).max(px(0.0));
        let title_bounds = Bounds {
            origin: point(title_left, inner_y),
            size: size(title_w, header_h),
        };
        let body_bounds = Bounds {
            origin: point(
                inner_x + inner_b,
                inner_y + header_h + pad + inner_b,
            ),
            size: size(
                cell_w * ascii.grid_width as f32,
                cell_h * ascii.grid_height as f32,
            ),
        };

        Self {
            card_bounds,
            header_bounds,
            title_bounds,
            body_bounds,
            cell_width: cell_w,
            cell_height: cell_h,
            grid_width: ascii.grid_width,
            grid_height: ascii.grid_height,
        }
    }

    /// Maps a stage-local point inside the grid body to `(col, row)`.
    pub fn cell_at(&self, pt: Point<Pixels>) -> Option<(usize, usize)> {
        if self.grid_width == 0 || self.grid_height == 0 {
            return None;
        }
        let local_x = pt.x - self.body_bounds.origin.x;
        let local_y = pt.y - self.body_bounds.origin.y;
        if local_x < px(0.0) || local_y < px(0.0) {
            return None;
        }
        let gx = (local_x / self.cell_width).floor() as isize;
        let gy = (local_y / self.cell_height).floor() as isize;
        if gx < 0 || gy < 0 {
            return None;
        }
        let (gx, gy) = (gx as usize, gy as usize);
        (gx < self.grid_width && gy < self.grid_height).then_some((gx, gy))
    }

    /// Maps a stage-local point to the nearest clamped `(col, row)` inside the grid body.
    pub fn cell_clamped(&self, pt: Point<Pixels>) -> Option<(usize, usize)> {
        if self.grid_width == 0 || self.grid_height == 0 {
            return None;
        }
        let local_x = pt.x - self.body_bounds.origin.x;
        let local_y = pt.y - self.body_bounds.origin.y;
        let gx = ((local_x / self.cell_width).floor() as isize)
            .clamp(0, self.grid_width.saturating_sub(1) as isize) as usize;
        let gy = ((local_y / self.cell_height).floor() as isize)
            .clamp(0, self.grid_height.saturating_sub(1) as isize) as usize;
        Some((gx, gy))
    }

    /// Maps a stage-local point to the nearest clamped grid boundary line `(0..=grid_width, 0..=grid_height)`.
    pub fn grid_line_clamped(&self, pt: Point<Pixels>) -> Option<(i32, i32)> {
        if self.grid_width == 0 || self.grid_height == 0 {
            return None;
        }
        let local_x = pt.x - self.body_bounds.origin.x;
        let local_y = pt.y - self.body_bounds.origin.y;
        let col = ((local_x / self.cell_width).round() as i32).clamp(0, self.grid_width as i32);
        let row = ((local_y / self.cell_height).round() as i32).clamp(0, self.grid_height as i32);
        Some((col, row))
    }

    /// Hit-tests `pt` against the header or cell grid.
    pub fn hit_test(&self, pt: Point<Pixels>) -> Option<AsciiHitZone> {
        if self.header_bounds.contains(&pt) {
            return Some(AsciiHitZone::Header);
        }
        if self.body_bounds.contains(&pt) {
            return self
                .cell_at(pt)
                .map(|(gx, gy)| AsciiHitZone::GridCell(gx, gy));
        }
        None
    }

    /// Stage-local center points of the 8 resize handles for an inclusive cell rectangle.
    pub fn layer_handle_points(
        &self,
        rect: ((usize, usize), (usize, usize)),
    ) -> [(AsciiLayerHandle, Point<Pixels>); 8] {
        let (a, b) = rect;
        let sx = a.0.min(b.0);
        let sy = a.1.min(b.1);
        let ex = a.0.max(b.0);
        let ey = a.1.max(b.1);
        let left = self.body_bounds.origin.x + self.cell_width * sx as f32;
        let top = self.body_bounds.origin.y + self.cell_height * sy as f32;
        let right = self.body_bounds.origin.x + self.cell_width * (ex + 1) as f32;
        let bottom = self.body_bounds.origin.y + self.cell_height * (ey + 1) as f32;
        let mid_x = (left + right) * 0.5;
        let mid_y = (top + bottom) * 0.5;
        [
            (AsciiLayerHandle::TopLeft, point(left, top)),
            (AsciiLayerHandle::Top, point(mid_x, top)),
            (AsciiLayerHandle::TopRight, point(right, top)),
            (AsciiLayerHandle::Right, point(right, mid_y)),
            (AsciiLayerHandle::BottomRight, point(right, bottom)),
            (AsciiLayerHandle::Bottom, point(mid_x, bottom)),
            (AsciiLayerHandle::BottomLeft, point(left, bottom)),
            (AsciiLayerHandle::Left, point(left, mid_y)),
        ]
    }

    /// Hit-tests the 8 resize handles around `rect` using an `8.0` px radius.
    pub fn hit_test_layer_handle(
        &self,
        pt: Point<Pixels>,
        rect: ((usize, usize), (usize, usize)),
    ) -> Option<AsciiLayerHandle> {
        let r = px(8.0);
        for (handle, center) in self.layer_handle_points(rect) {
            if (pt.x - center.x).abs() <= r && (pt.y - center.y).abs() <= r {
                return Some(handle);
            }
        }
        None
    }
}

pub(crate) fn render_canvas_ascii_artboard(
    shape: &CanvasShape,
    ascii: &CanvasAsciiArtboard,
    theme: &Theme,
) -> AnyElement {
    let z = ascii.zoom.max(0.05);
    let scale = (ascii.header_height / 28.0).clamp(0.25, 8.0);
    let scaled_theme = theme.scaled(z * scale);
    let med_radius = px(scaled_theme.frame.radius(FrameTier::Medium));
    let small_radius = px(scaled_theme.frame.radius(FrameTier::Small));
    let pad = px(ascii_frame_padding(ascii.header_height) * z);
    let pill_px = px(8.0 * scale * z);
    let pill_icon = px((12.0 * scale).clamp(4.0, 48.0) * z);
    let small_gap = px(4.0 * scale * z);

    let cell_w = px(ascii.cell_width.max(1.0) * z);
    let cell_h = px(ascii.cell_height.max(1.0) * z);
    let header_h = px(ascii.header_height * z);
    let outer_b = px(1.0);
    let inner_b = px(1.0);
    let grid_w = ascii.grid_width;
    let grid_h = ascii.grid_height;
    let font_size = px(ascii.font_size * z).max(px(4.0));
    let label_size = px(12.0 * scale * z).max(px(4.0));

    let shell_bg = to_hsla(theme.panel.bg);
    let shell_border = to_hsla(theme.border);
    let field_bg = to_hsla(theme.field.bg);
    let field_border = to_hsla(theme.field.border);
    let title_color = to_hsla(theme.text.primary);
    let accent = to_hsla(theme.accent);
    let mut highlight_bg = accent;
    highlight_bg.a = 0.14;
    let mut selection_bg = accent;
    selection_bg.a = 0.16;

    let canvas_is_dark =
        (0.299 * ascii.bg.r + 0.587 * ascii.bg.g + 0.114 * ascii.bg.b) < 0.5;
    let app_is_dark = theme.appearance == Appearance::Dark;
    let (well_bg, text_color, grid_color) = if canvas_is_dark == app_is_dark {
        (
            to_hsla(if app_is_dark {
                theme.field.bg
            } else {
                theme.panel.bg
            }),
            to_hsla(theme.text.primary),
            to_hsla(theme.border.with_alpha(if app_is_dark { 0.35 } else { 0.48 })),
        )
    } else {
        (
            to_hsla(ascii.bg),
            to_hsla(ascii.text_color),
            to_hsla(ascii.grid_color),
        )
    };

    let outer_border = if ascii.is_selected || ascii.edit_mode {
        accent
    } else {
        shell_border
    };

    let inner_w = (shape.size.width - (outer_b + pad) * 2.0).max(px(0.0));
    let title_bar = div()
        .absolute()
        .left(pad)
        .top(pad)
        .w(inner_w)
        .h(header_h)
        .flex()
        .items_center()
        .px(pill_px)
        .gap(small_gap)
        .bg(field_bg)
        .rounded(small_radius)
        .overflow_hidden()
        .font_family(UI_FONT_FAMILY)
        .when(pill_icon >= px(4.0), |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("grid-dots")
                            .size(crate::canvas::quantize_canvas_icon_px(pill_icon))
                            .color(theme.accent),
                    ),
            )
        })
        .child(if ascii.editing_title {
            div().flex_1().min_w(px(0.0)).into_any_element()
        } else {
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_color(title_color)
                .text_size(label_size)
                .font_weight(FontWeight::SEMIBOLD)
                .text_ellipsis()
                .whitespace_nowrap()
                .child(ascii.title.clone())
                .into_any_element()
        });

    let cells = Arc::clone(&ascii.cells);
    let show_grid = ascii.show_grid;
    let edit_mode = ascii.edit_mode;
    let hover_cell = ascii.hover_cell;
    let selection = ascii.selection;
    let text_cursor = ascii.text_cursor;
    let selected_layer_bounds = ascii.selected_layer_bounds;
    let selected_layer_locked = ascii.selected_layer_locked;
    let handle_fill = to_hsla(theme.panel.bg);

    let body = div()
        .absolute()
        .left(pad)
        .top(pad + header_h + pad)
        .w(cell_w * grid_w as f32 + inner_b * 2.0)
        .h(cell_h * grid_h as f32 + inner_b * 2.0)
        .bg(well_bg)
        .rounded(small_radius)
        .border_1()
        .border_color(field_border)
        .overflow_hidden()
        .when(edit_mode, |el| {
            el.cursor(if ascii.pan_cursor {
                CursorStyle::OpenHand
            } else {
                CursorStyle::Crosshair
            })
        })
        .child(
            canvas(
                |_bounds, _window, _cx| {},
                move |bounds, _prepaint, window, cx| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        if show_grid && cell_w >= px(2.0) && cell_h >= px(2.0) {
                            let total_h = cell_h * grid_h as f32;
                            let total_w = cell_w * grid_w as f32;
                            for x in 0..=grid_w {
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(
                                            bounds.origin.x + cell_w * x as f32,
                                            bounds.origin.y,
                                        ),
                                        size: size(px(1.0), total_h),
                                    },
                                    grid_color,
                                ));
                            }
                            for y in 0..=grid_h {
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(
                                            bounds.origin.x,
                                            bounds.origin.y + cell_h * y as f32,
                                        ),
                                        size: size(total_w, px(1.0)),
                                    },
                                    grid_color,
                                ));
                            }
                        }

                        if font_size >= px(3.0) && cell_h >= px(2.0) {
                            let font = Font {
                                family: SharedString::from(MONO_FONT_FAMILY),
                                weight: FontWeight::NORMAL,
                                style: FontStyle::Normal,
                                features: FontFeatures::default(),
                                fallbacks: None,
                            };
                            let mut shaped_cache: HashMap<char, ShapedLine> = HashMap::new();
                            for y in 0..grid_h {
                                for x in 0..grid_w {
                                    let ch = cells.get(y * grid_w + x).copied().unwrap_or(' ');
                                    if ch == ' ' {
                                        continue;
                                    }
                                    let shaped = shaped_cache.entry(ch).or_insert_with(|| {
                                        let s = SharedString::from(ch.to_string());
                                        let run = TextRun {
                                            len: s.len(),
                                            font: font.clone(),
                                            color: text_color,
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        };
                                        window.text_system().shape_line(s, font_size, &[run], None)
                                    });
                                    let pos = point(
                                        bounds.origin.x + cell_w * x as f32,
                                        bounds.origin.y + cell_h * y as f32,
                                    );
                                    let _ = shaped.paint(
                                        pos,
                                        cell_h,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }
                        }

                        if edit_mode {
                            if let Some((hx, hy)) = hover_cell
                                && hx < grid_w
                                && hy < grid_h
                            {
                                window.paint_quad(quad(
                                    Bounds {
                                        origin: point(
                                            bounds.origin.x + cell_w * hx as f32,
                                            bounds.origin.y + cell_h * hy as f32,
                                        ),
                                        size: size(cell_w, cell_h),
                                    },
                                    px(0.0),
                                    highlight_bg,
                                    Edges::all(px(1.0)),
                                    accent,
                                    BorderStyle::Solid,
                                ));
                            }

                            if let Some((a, b)) = selection
                                && grid_w > 0
                                && grid_h > 0
                            {
                                let sx = a.0.min(b.0).min(grid_w - 1);
                                let sy = a.1.min(b.1).min(grid_h - 1);
                                let ex = a.0.max(b.0).min(grid_w - 1);
                                let ey = a.1.max(b.1).min(grid_h - 1);
                                window.paint_quad(quad(
                                    Bounds {
                                        origin: point(
                                            bounds.origin.x + cell_w * sx as f32,
                                            bounds.origin.y + cell_h * sy as f32,
                                        ),
                                        size: size(
                                            cell_w * (ex - sx + 1) as f32,
                                            cell_h * (ey - sy + 1) as f32,
                                        ),
                                    },
                                    px(0.0),
                                    selection_bg,
                                    Edges::all(px(1.0)),
                                    accent,
                                    BorderStyle::Solid,
                                ));
                            }

                            if let Some((tx, ty)) = text_cursor
                                && tx < grid_w
                                && ty < grid_h
                            {
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(
                                            bounds.origin.x + cell_w * tx as f32,
                                            bounds.origin.y + cell_h * ty as f32,
                                        ),
                                        size: size(px(2.0), cell_h),
                                    },
                                    accent,
                                ));
                            }

                            if let Some((a, b)) = selected_layer_bounds
                                && grid_w > 0
                                && grid_h > 0
                            {
                                let sx = a.0.min(b.0).min(grid_w - 1);
                                let sy = a.1.min(b.1).min(grid_h - 1);
                                let ex = a.0.max(b.0).min(grid_w - 1);
                                let ey = a.1.max(b.1).min(grid_h - 1);
                                let left = bounds.origin.x + cell_w * sx as f32;
                                let top = bounds.origin.y + cell_h * sy as f32;
                                let rw = cell_w * (ex - sx + 1) as f32;
                                let rh = cell_h * (ey - sy + 1) as f32;
                                window.paint_quad(quad(
                                    Bounds {
                                        origin: point(left, top),
                                        size: size(rw, rh),
                                    },
                                    px(0.0),
                                    gpui::transparent_black(),
                                    Edges::all(px(1.5)),
                                    accent,
                                    BorderStyle::Solid,
                                ));
                                if !selected_layer_locked {
                                    let right = left + rw;
                                    let bottom = top + rh;
                                    let mid_x = (left + right) * 0.5;
                                    let mid_y = (top + bottom) * 0.5;
                                    let hs = px(7.0);
                                    let half = px(3.5);
                                    for (hx, hy) in [
                                        (left, top),
                                        (mid_x, top),
                                        (right, top),
                                        (right, mid_y),
                                        (right, bottom),
                                        (mid_x, bottom),
                                        (left, bottom),
                                        (left, mid_y),
                                    ] {
                                        window.paint_quad(quad(
                                            Bounds {
                                                origin: point(hx - half, hy - half),
                                                size: size(hs, hs),
                                            },
                                            px(1.0),
                                            handle_fill,
                                            Edges::all(px(1.5)),
                                            accent,
                                            BorderStyle::Solid,
                                        ));
                                    }
                                }
                            }
                        }
                    });
                },
            )
            .size_full(),
        );

    div()
        .id(SharedString::from(format!("canvas-ascii-{}", shape.id)))
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .bg(shell_bg)
        .rounded(med_radius)
        .border_1()
        .border_color(outer_border)
        .shadow(elevation_shadows(&scaled_theme, Elevation::Dock))
        .child(title_bar)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ascii() -> CanvasAsciiArtboard {
        CanvasAsciiArtboard {
            title: "Board".into(),
            grid_width: 10,
            grid_height: 5,
            cell_width: 10.0,
            cell_height: 17.0,
            cells: Arc::new(vec![' '; 50]),
            font_size: 17.0,
            header_height: 28.0,
            border_width: 1.0,
            corner_radius: 10.0,
            bg: Color::WHITE,
            border: Color::BLACK,
            header_bg: Color::WHITE,
            text_color: Color::BLACK,
            muted_color: Color::BLACK,
            grid_color: Color::BLACK,
            show_grid: true,
            zoom: 1.0,
            is_selected: false,
            edit_mode: false,
            pan_cursor: false,
            hover_cell: None,
            selection: None,
            text_cursor: None,
            editing_title: false,
            selected_layer_bounds: None,
            selected_layer_locked: false,
        }
    }

    #[test]
    fn ascii_layout_maps_header_and_cells() {
        let ascii = sample_ascii();
        let layout = AsciiArtboardLayout::from_view(
            Bounds {
                origin: point(px(100.0), px(50.0)),
                size: size(px(112.0), px(129.0)),
            },
            &ascii,
        );
        // Header pill starts at (100+1+4, 50+1+4) = (105, 55), height 28 -> y in [55, 83)
        assert_eq!(
            layout.hit_test(point(px(120.0), px(68.0))),
            Some(AsciiHitZone::Header)
        );
        // Body starts at x=100+1+4+1=106, y=50+1+4+28+4+1=88
        assert_eq!(
            layout.hit_test(point(px(120.0), px(108.0))),
            Some(AsciiHitZone::GridCell(1, 1))
        );
        assert_eq!(
            layout.cell_clamped(point(px(500.0), px(500.0))),
            Some((9, 4))
        );
        assert_eq!(layout.cell_clamped(point(px(0.0), px(0.0))), Some((0, 0)));
    }

    #[test]
    fn ascii_layer_handles_hit_test_grid_lines_and_cursors() {
        for zoom in [1.0f32, 2.0f32] {
            let mut ascii = sample_ascii();
            ascii.zoom = zoom;
            let layout = AsciiArtboardLayout::from_view(
                Bounds {
                    origin: point(px(100.0), px(50.0)),
                    size: size(px(112.0 * zoom), px(129.0 * zoom)),
                },
                &ascii,
            );
            let rect = ((2, 1), (6, 3));
            let pts = layout.layer_handle_points(rect);
            assert_eq!(pts.len(), 8);
            for (handle, center) in pts {
                assert_eq!(
                    layout.hit_test_layer_handle(center, rect),
                    Some(handle),
                    "zoom={zoom} handle={handle:?}"
                );
            }
            // Corner & edge handle centers map to exact grid boundary lines without off-by-one jump.
            assert_eq!(layout.grid_line_clamped(pts[0].1), Some((2, 1))); // TopLeft
            assert_eq!(layout.grid_line_clamped(pts[2].1), Some((7, 1))); // TopRight
            assert_eq!(layout.grid_line_clamped(pts[4].1), Some((7, 4))); // BottomRight
            assert_eq!(layout.grid_line_clamped(pts[6].1), Some((2, 4))); // BottomLeft
            assert_eq!(layout.grid_line_clamped(point(px(0.0), px(0.0))), Some((0, 0)));
            assert_eq!(
                layout.grid_line_clamped(point(px(5000.0), px(5000.0))),
                Some((10, 5))
            );
        }

        assert_eq!(
            AsciiLayerHandle::TopLeft.cursor(),
            CursorStyle::ResizeUpLeftDownRight
        );
        assert_eq!(
            AsciiLayerHandle::BottomRight.cursor(),
            CursorStyle::ResizeUpLeftDownRight
        );
        assert_eq!(
            AsciiLayerHandle::TopRight.cursor(),
            CursorStyle::ResizeUpRightDownLeft
        );
        assert_eq!(
            AsciiLayerHandle::BottomLeft.cursor(),
            CursorStyle::ResizeUpRightDownLeft
        );
        assert_eq!(AsciiLayerHandle::Top.cursor(), CursorStyle::ResizeUpDown);
        assert_eq!(AsciiLayerHandle::Bottom.cursor(), CursorStyle::ResizeUpDown);
        assert_eq!(
            AsciiLayerHandle::Left.cursor(),
            CursorStyle::ResizeLeftRight
        );
        assert_eq!(
            AsciiLayerHandle::Right.cursor(),
            CursorStyle::ResizeLeftRight
        );
    }
}
