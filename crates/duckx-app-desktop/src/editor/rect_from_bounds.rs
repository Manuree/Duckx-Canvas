//! "Rectangle from Bounds" — a padded rectangle matching one image's frame.
//!
//! The rectangle is not created until the user clicks the canvas. Escape, a
//! tool change, or another transient popover discards the dashed preview.
//! Padding is in world units, added on each side of the image's visual size.
//! The new path keeps the image's rotation and stays centered on it.

use super::*;

/// Smallest width or height the preview or committed rectangle may reach.
const MIN_RECT_DIMENSION: f32 = 1.0;
/// Padding scrub range, matching the previous editor's numeric field.
const PADDING_LIMIT: f32 = 2000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RectFromBoundsPreview {
    source: ObjectId,
    padding: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InflatedImageRect {
    pub transform: Transform2D,
    pub width: f32,
    pub height: f32,
}

/// Oriented rectangle centered on `image_transform`'s box, grown by `padding`.
///
/// Visual size is `width/height` times the absolute scale. The result uses
/// scale `1` so `padding` stays in world units instead of being scaled again.
pub(crate) fn inflate_image_bounds(
    image_transform: Transform2D,
    image_width: f32,
    image_height: f32,
    padding: f32,
) -> InflatedImageRect {
    let padding = clamp_rect_padding(padding);
    let size = Vec2::new(image_width, image_height);
    let visual_w = (image_width * image_transform.scale.x).abs();
    let visual_h = (image_height * image_transform.scale.y).abs();
    let width = (visual_w + padding * 2.0).max(MIN_RECT_DIMENSION);
    let height = (visual_h + padding * 2.0).max(MIN_RECT_DIMENSION);
    let center = image_transform.map_point(Vec2::new(size.x * 0.5, size.y * 0.5), size);
    InflatedImageRect {
        transform: Transform2D {
            translation: Vec2::new(center.x - width * 0.5, center.y - height * 0.5),
            rotation: image_transform.rotation,
            scale: Vec2::new(1.0, 1.0),
        },
        width,
        height,
    }
}

pub(crate) fn clamp_rect_padding(padding: f32) -> f32 {
    if padding.is_finite() {
        padding.clamp(-PADDING_LIMIT, PADDING_LIMIT)
    } else {
        0.0
    }
}

impl Editor {
    pub(crate) fn rect_bounds_open_for(&self, id: ObjectId) -> bool {
        self.rect_bounds.is_some_and(|preview| preview.source == id)
    }

    pub(crate) fn rect_bounds_padding(&self) -> f32 {
        self.rect_bounds
            .map(|preview| preview.padding)
            .unwrap_or(0.0)
    }

    pub(crate) fn set_rect_bounds_padding(&mut self, padding: f32, cx: &mut Context<Self>) {
        let Some(preview) = self.rect_bounds.as_mut() else {
            return;
        };
        preview.padding = clamp_rect_padding(padding);
        cx.notify();
    }

    pub(crate) fn toggle_rectangle_from_bounds(
        &mut self,
        source: ObjectId,
        cx: &mut Context<Self>,
    ) {
        if self.rect_bounds_open_for(source) {
            self.cancel_rectangle_from_bounds();
            cx.notify();
        } else {
            self.start_rectangle_from_bounds(source, cx);
        }
    }

    pub(crate) fn start_rectangle_from_bounds(&mut self, source: ObjectId, cx: &mut Context<Self>) {
        if !matches!(
            self.session.document().object_payload(source),
            Some(Payload::Image(_))
        ) {
            return;
        }
        self.bento.close();
        self.rect_bounds = Some(RectFromBoundsPreview {
            source,
            padding: 0.0,
        });
        if self.session.selection().len() != 1 || !self.session.selection().contains(source) {
            self.session.select_only(source);
        }
        cx.notify();
    }

    /// Drops the preview without creating an object.
    pub(crate) fn cancel_rectangle_from_bounds(&mut self) -> bool {
        self.rect_bounds.take().is_some()
    }

    /// Writes the preview into one undo step and selects the new rectangle.
    pub(crate) fn commit_rectangle_from_bounds(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.rect_bounds.take() else {
            return;
        };
        let Some(inflated) = self.inflated_rect(preview) else {
            cx.notify();
            return;
        };
        let parent = self
            .session
            .document()
            .object(preview.source)
            .and_then(|object| object.parent());
        let mut path = VectorPath::rectangle(inflated.width, inflated.height, 0.0);
        self.styles.recent.apply_to_path(&mut path);
        let name = format!("Rectangle {}", self.session.document().object_count() + 1);
        let _ = self.session.exec(AddObject {
            name,
            object: NewObject::Path(path),
            transform: inflated.transform,
            parent,
        });
        self.session.set_mode(EditorMode::Object);
        self.session.set_tool(ToolKind::Select);
        cx.notify();
    }

    pub(crate) fn push_rect_from_bounds_preview(&self, shapes: &mut Vec<CanvasShape>, fill: Color) {
        let Some(preview) = self.rect_bounds else {
            return;
        };
        let Some(inflated) = self.inflated_rect(preview) else {
            return;
        };
        let mut path = VectorPath::rectangle(inflated.width, inflated.height, 0.0);
        self.styles.recent.apply_to_path(&mut path);
        let viewport = self.session.context().viewport();
        shapes.push(outline_shape(
            "rect-from-bounds",
            inflated.transform,
            &path,
            path.size(),
            viewport,
            fill,
            true,
        ));
    }

    fn inflated_rect(&self, preview: RectFromBoundsPreview) -> Option<InflatedImageRect> {
        let document = self.session.document();
        let object = document.object(preview.source)?;
        let Payload::Image(image) = document.object_payload(preview.source)? else {
            return None;
        };
        Some(inflate_image_bounds(
            object.transform(),
            image.width,
            image.height,
            preview.padding,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::inflate_image_bounds;
    use duckx_core::{Transform2D, Vec2};

    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-3, "{actual} != {expected}");
    }

    #[test]
    fn zero_padding_matches_an_unscaled_image() {
        let inflated = inflate_image_bounds(Transform2D::IDENTITY, 100.0, 40.0, 0.0);
        near(inflated.width, 100.0);
        near(inflated.height, 40.0);
        near(inflated.transform.translation.x, 0.0);
        near(inflated.transform.translation.y, 0.0);
        near(inflated.transform.rotation, 0.0);
    }

    #[test]
    fn padding_grows_both_sides_around_the_same_center() {
        let image = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            rotation: 0.0,
            scale: Vec2::new(1.0, 1.0),
        };
        let inflated = inflate_image_bounds(image, 100.0, 40.0, 10.0);
        near(inflated.width, 120.0);
        near(inflated.height, 60.0);
        near(inflated.transform.translation.x, 0.0);
        near(inflated.transform.translation.y, 10.0);
    }

    #[test]
    fn scale_is_baked_into_the_rectangle_and_padding_stays_in_world_units() {
        let image = Transform2D {
            translation: Vec2::new(10.0, 20.0),
            rotation: 0.4,
            scale: Vec2::new(2.0, -2.0),
        };
        let inflated = inflate_image_bounds(image, 100.0, 40.0, 5.0);
        near(inflated.width, 210.0);
        near(inflated.height, 90.0);
        near(inflated.transform.rotation, 0.4);
        near(inflated.transform.scale.x, 1.0);
        near(inflated.transform.scale.y, 1.0);
        let center = inflated.transform.map_point(
            Vec2::new(inflated.width * 0.5, inflated.height * 0.5),
            Vec2::new(inflated.width, inflated.height),
        );
        near(center.x, 60.0);
        near(center.y, 40.0);
    }

    #[test]
    fn negative_padding_cannot_collapse_the_rectangle() {
        let inflated = inflate_image_bounds(Transform2D::IDENTITY, 10.0, 10.0, -100.0);
        near(inflated.width, 1.0);
        near(inflated.height, 1.0);
        near(inflated.transform.translation.x, 4.5);
        near(inflated.transform.translation.y, 4.5);
    }
}
