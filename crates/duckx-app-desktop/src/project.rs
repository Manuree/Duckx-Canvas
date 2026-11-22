//! Project a session into canvas view models. This is the only place that
//! knows both `duckx-core` types and `gpui-duckx` shape structs.

use std::sync::Arc;

use duckx_core::{AssetId, ObjectId, Payload, Session, TextAlign, Transform2D, Vec2, Viewport};
use gpui::{
    Font, FontFeatures, FontStyle, FontWeight, Hsla, Pixels, Point, RenderImage, SharedString,
    Size, StrikethroughStyle, TextRun, black, point, px, size,
};
use gpui_duckx::{
    CanvasGrid, CanvasLabel, CanvasOutline, CanvasOutlinePoint, CanvasSelection, CanvasShape,
    CanvasTextAlign, Color, UI_FONT_FAMILY,
};

struct PlacedBox {
    origin: Point<Pixels>,
    size: Size<Pixels>,
    rotation_degrees: f32,
}

fn place_box(viewport: Viewport, transform: Transform2D, local: Vec2) -> PlacedBox {
    let zoom = viewport.zoom();
    let screen_w = (local.x * transform.scale.x).abs() * zoom;
    let screen_h = (local.y * transform.scale.y).abs() * zoom;
    let center = viewport.world_to_screen(Vec2::new(
        transform.translation.x + local.x * 0.5,
        transform.translation.y + local.y * 0.5,
    ));
    PlacedBox {
        origin: point(px(center.x - screen_w * 0.5), px(center.y - screen_h * 0.5)),
        size: size(px(screen_w), px(screen_h)),
        rotation_degrees: transform.rotation.to_degrees(),
    }
}

/// Base world spacing of the canvas lattice. Minor lines double when zoomed out.
const GRID_WORLD: f32 = 24.0;

pub fn object_key(index: u32, generation: u32) -> String {
    format!("{index}:{generation}")
}

/// Visible shapes, selection boxes, and the grid, all in stage pixels.
pub fn project(
    session: &Session,
    rectangle_fill: Color,
    image_fill: Color,
    editing: Option<ObjectId>,
    mut image_frame: impl FnMut(AssetId, f32) -> Option<Arc<RenderImage>>,
) -> (Vec<CanvasShape>, Vec<CanvasSelection>, CanvasGrid) {
    let viewport = session.context().viewport();
    let zoom = viewport.zoom();
    let mut shapes = Vec::new();
    for id in session.document().query_viewport(viewport.world_bounds()) {
        let Some(object) = session.document().object(id) else {
            continue;
        };
        let Some(payload) = session.document().object_payload(id) else {
            continue;
        };
        let (fill, radius, stroke, stroke_width, stroke_dashed, image, label) = match &payload {
            Payload::Path(_) => (
                rectangle_fill,
                0.0,
                Color::TRANSPARENT,
                0.0,
                false,
                None,
                None,
            ),
            Payload::Image(image) => (
                image_fill,
                0.0,
                Color::TRANSPARENT,
                0.0,
                false,
                image_frame(image.asset, object.transform().rotation.to_degrees()),
                None,
            ),
            Payload::Text(text) => {
                let scale_x = object.transform().scale.x.abs() * zoom;
                let scale_y = object.transform().scale.y.abs() * zoom;
                let family = text
                    .font_family
                    .as_deref()
                    .filter(|family| !family.is_empty())
                    .unwrap_or(UI_FONT_FAMILY);
                let label = (editing != Some(id)).then(|| CanvasLabel {
                    content: text.content.to_string().into(),
                    font_family: SharedString::from(family),
                    font_size: px(text.font_size * scale_y),
                    line_height: px(text.line_height * scale_y),
                    color: core_color(text.color),
                    padding_x: px(text.padding * scale_x),
                    padding_y: px(text.padding * scale_y * 0.6),
                    weight: text.weight,
                    italic: text.italic,
                    strikethrough: text.strikethrough,
                    align: match text.align {
                        TextAlign::Left => CanvasTextAlign::Left,
                        TextAlign::Center => CanvasTextAlign::Center,
                        TextAlign::Right => CanvasTextAlign::Right,
                    },
                });
                (
                    core_color(text.fill),
                    text.corner_radius * zoom,
                    core_color(text.stroke),
                    text.stroke_width * zoom,
                    text.border_dashed,
                    None,
                    label,
                )
            }
        };
        let placed = place_box(viewport, object.transform(), payload.size());
        let radius = if placed.rotation_degrees.abs() < 0.05 {
            radius
        } else {
            0.0
        };
        let outline = match &payload {
            Payload::Path(path) => Some(path_outline(
                viewport,
                object.transform(),
                path,
                path.size(),
            )),
            Payload::Image(_) | Payload::Text(_) => None,
        };
        shapes.push(CanvasShape {
            id: object_key(id.index(), id.generation()).into(),
            origin: placed.origin,
            size: placed.size,
            rotation_degrees: placed.rotation_degrees,
            corner_radius: px(radius.max(0.0)),
            fill,
            stroke,
            stroke_width: px(stroke_width.max(0.0)),
            stroke_dashed,
            image,
            label,
            outline,
        });
    }

    let mut selections = Vec::new();
    for id in session.selection().iter() {
        let Some(object) = session.document().object(id) else {
            continue;
        };
        let Some(payload) = session.document().object_payload(id) else {
            continue;
        };
        let placed = place_box(viewport, object.transform(), payload.size());
        selections.push(CanvasSelection {
            id: object_key(id.index(), id.generation()).into(),
            origin: placed.origin,
            size: placed.size,
            rotation_degrees: placed.rotation_degrees,
        });
    }

    let zero = viewport.world_to_screen(Vec2::ZERO);
    let grid = CanvasGrid {
        step: px(GRID_WORLD * zoom),
        origin: point(px(zero.x), px(zero.y)),
    };
    (shapes, selections, grid)
}

pub fn project_bounds(session: &Session, id: ObjectId) -> Option<gpui::Bounds<Pixels>> {
    let object = session.document().object(id)?;
    let payload = session.document().object_payload(id)?;
    let placed = place_box(
        session.context().viewport(),
        object.transform(),
        payload.size(),
    );
    Some(gpui::Bounds {
        origin: placed.origin,
        size: placed.size,
    })
}

/// Screen-space typography for the in-place text editor.
#[derive(Clone, Debug)]
pub struct TextPaint {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub color: Hsla,
    pub weight: f32,
    pub italic: bool,
    pub strikethrough: bool,
    pub align: gpui::TextAlign,
    pub padding_x: Pixels,
    pub padding_y: Pixels,
}

impl Default for TextPaint {
    fn default() -> Self {
        Self {
            font_family: UI_FONT_FAMILY.into(),
            font_size: px(24.0),
            line_height: px(30.0),
            color: black(),
            weight: 500.0,
            italic: false,
            strikethrough: false,
            align: gpui::TextAlign::Left,
            padding_x: px(2.0),
            padding_y: px(1.2),
        }
    }
}

impl TextPaint {
    pub fn run(&self, len: usize) -> TextRun {
        TextRun {
            len,
            font: Font {
                family: self.font_family.clone(),
                weight: FontWeight(self.weight),
                style: if self.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
                features: FontFeatures::default(),
                fallbacks: None,
            },
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: self.strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.0).max(self.font_size * 0.06),
                color: Some(self.color),
            }),
        }
    }
}

pub fn text_paint(text: &duckx_core::Text, scale_x: f32, scale_y: f32) -> TextPaint {
    let family = text
        .font_family
        .as_deref()
        .filter(|family| !family.is_empty())
        .unwrap_or(UI_FONT_FAMILY);
    TextPaint {
        font_family: SharedString::from(family),
        font_size: px((text.font_size * scale_y).max(1.0)),
        line_height: px((text.line_height * scale_y).max(1.0)),
        color: gpui_duckx::to_hsla(core_color(text.color)),
        weight: text.weight,
        italic: text.italic,
        strikethrough: text.strikethrough,
        align: match text.align {
            TextAlign::Left => gpui::TextAlign::Left,
            TextAlign::Center => gpui::TextAlign::Center,
            TextAlign::Right => gpui::TextAlign::Right,
        },
        padding_x: px(text.padding * scale_x),
        padding_y: px(text.padding * scale_y * 0.6),
    }
}

/// Screen-space outline. `pivot` is the local box the transform scales around.
///
/// Points may sit outside `0..pivot` while a drag is unnormalized. Pass the
/// size from gesture start in that case. A committed path uses `path.size()`.
pub fn path_outline(
    viewport: Viewport,
    transform: Transform2D,
    path: &duckx_core::VectorPath,
    pivot: Vec2,
) -> CanvasOutline {
    CanvasOutline {
        closed: path.closed,
        points: path
            .points
            .iter()
            .map(|point| CanvasOutlinePoint {
                anchor: screen_point(viewport, transform, point.anchor, pivot),
                handle_in: point.handle_in.map(|offset| {
                    screen_point(
                        viewport,
                        transform,
                        Vec2::new(point.anchor.x + offset.x, point.anchor.y + offset.y),
                        pivot,
                    )
                }),
                handle_out: point.handle_out.map(|offset| {
                    screen_point(
                        viewport,
                        transform,
                        Vec2::new(point.anchor.x + offset.x, point.anchor.y + offset.y),
                        pivot,
                    )
                }),
            })
            .collect(),
    }
}

fn screen_point(
    viewport: Viewport,
    transform: Transform2D,
    local: Vec2,
    pivot: Vec2,
) -> gpui::Point<Pixels> {
    let screen = viewport.world_to_screen(transform.map_point(local, pivot));
    point(px(screen.x), px(screen.y))
}

fn core_color(color: duckx_core::Rgba) -> Color {
    Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{AddObject, NewObject, OpResult, Session, Transform2D, VectorPath};

    #[test]
    fn identity_rectangle_projects_from_the_camera_center() {
        let mut session = Session::new(Vec2::new(200.0, 200.0));
        let added = session.exec(AddObject {
            name: "box".into(),
            object: NewObject::Path(VectorPath::rectangle(10.0, 10.0, 0.0)),
            transform: Transform2D::IDENTITY,
            parent: None,
        });
        let OpResult::Done(_) = added else {
            panic!("add failed");
        };
        let (shapes, selections, _) = project(
            &session,
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            None,
            |_, _| None,
        );
        assert_eq!(shapes.len(), 1);
        assert!((shapes[0].origin.x.as_f32() - 100.0).abs() < 0.01);
        assert!((shapes[0].origin.y.as_f32() - 100.0).abs() < 0.01);
        assert!((shapes[0].size.width.as_f32() - 10.0).abs() < 0.01);
        let outline = shapes[0].outline.as_ref().unwrap();
        assert!(outline.closed);
        assert_eq!(outline.points.len(), 4);
        assert!(outline.points.iter().all(|point| point.handle_in.is_none()));
        assert!((outline.points[0].anchor.x.as_f32() - 100.0).abs() < 0.01);
        assert_eq!(selections.len(), 1);
    }

    #[test]
    fn an_unnormalized_point_keeps_its_offset_from_the_pivot() {
        let session = Session::new(Vec2::new(200.0, 200.0));
        let path = VectorPath::try_new(
            vec![
                duckx_core::PathPoint::corner(Vec2::new(-4.0, 0.0)),
                duckx_core::PathPoint::corner(Vec2::new(10.0, 10.0)),
            ],
            false,
        )
        .unwrap();
        let outline = path_outline(
            session.context().viewport(),
            Transform2D::IDENTITY,
            &path,
            Vec2::new(10.0, 10.0),
        );
        assert!((outline.points[0].anchor.x.as_f32() - 96.0).abs() < 0.01);
        assert!((outline.points[1].anchor.x.as_f32() - 110.0).abs() < 0.01);
    }
}
