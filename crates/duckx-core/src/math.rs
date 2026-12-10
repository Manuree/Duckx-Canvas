//! 2D transforms and axis-aligned bounds (ROADMAP 2.2).
//!
//! [`Transform2D`] maps a local box into world space. Rotation and scale pivot
//! on the center of that box. [`Aabb`] is the axis-aligned hull of the mapped
//! corners. The document spatial index stores one of these per object.

use std::fmt;

/// World or local point, in canvas units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn rotate(self, radians: f32) -> Self {
        let (sin, cos) = radians.sin_cos();
        Self::new(self.x * cos - self.y * sin, self.x * sin + self.y * cos)
    }
}

impl fmt::Display for Vec2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {})", self.x, self.y)
    }
}

/// Inclusive axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec2,
    pub max: Vec2,
}

impl Aabb {
    pub fn from_points(points: impl IntoIterator<Item = Vec2>) -> Option<Self> {
        let mut points = points.into_iter();
        let first = points.next()?;
        let mut aabb = Self {
            min: first,
            max: first,
        };
        for point in points {
            aabb.min.x = aabb.min.x.min(point.x);
            aabb.min.y = aabb.min.y.min(point.y);
            aabb.max.x = aabb.max.x.max(point.x);
            aabb.max.y = aabb.max.y.max(point.y);
        }
        Some(aabb)
    }

    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn contains(self, point: Vec2) -> bool {
        point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
    }

    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }
}

/// Placement of a local box in world space.
///
/// `translation` is added after rotation and scale. The pivot is the center of
/// the local size passed to [`Transform2D::map_point`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform2D {
    pub translation: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
}

impl Transform2D {
    pub const IDENTITY: Self = Self {
        translation: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::new(1.0, 1.0),
    };

    pub fn map_point(self, local: Vec2, size: Vec2) -> Vec2 {
        let pivot = Vec2::new(size.x * 0.5, size.y * 0.5);
        let centered = Vec2::new(local.x - pivot.x, local.y - pivot.y);
        let scaled = Vec2::new(centered.x * self.scale.x, centered.y * self.scale.y);
        let rotated = scaled.rotate(self.rotation);
        Vec2::new(
            rotated.x + pivot.x + self.translation.x,
            rotated.y + pivot.y + self.translation.y,
        )
    }

    /// Scale then rotate. Translation is not applied. This is the delta of [`Self::map_point`].
    pub fn map_vector(self, vector: Vec2) -> Vec2 {
        Vec2::new(vector.x * self.scale.x, vector.y * self.scale.y).rotate(self.rotation)
    }

    /// Inverse of [`Self::map_vector`].
    pub fn unmap_vector(self, vector: Vec2) -> Vec2 {
        let rotated = vector.rotate(-self.rotation);
        let inv_x = if self.scale.x.abs() > 1e-8 {
            1.0 / self.scale.x
        } else {
            0.0
        };
        let inv_y = if self.scale.y.abs() > 1e-8 {
            1.0 / self.scale.y
        } else {
            0.0
        };
        Vec2::new(rotated.x * inv_x, rotated.y * inv_y)
    }

    /// Inverse of [`Self::map_point`]. A local point may lie outside `0..size`.
    pub fn unmap_point(self, world: Vec2, size: Vec2) -> Vec2 {
        let pivot = Vec2::new(size.x * 0.5, size.y * 0.5);
        let shifted = Vec2::new(
            world.x - self.translation.x - pivot.x,
            world.y - self.translation.y - pivot.y,
        );
        let scaled = shifted.rotate(-self.rotation);
        let inv_x = if self.scale.x.abs() > 1e-8 {
            1.0 / self.scale.x
        } else {
            0.0
        };
        let inv_y = if self.scale.y.abs() > 1e-8 {
            1.0 / self.scale.y
        } else {
            0.0
        };
        Vec2::new(scaled.x * inv_x + pivot.x, scaled.y * inv_y + pivot.y)
    }

    pub fn world_aabb(self, size: Vec2) -> Aabb {
        let corners = [
            Vec2::new(0.0, 0.0),
            Vec2::new(size.x, 0.0),
            Vec2::new(size.x, size.y),
            Vec2::new(0.0, size.y),
        ];
        Aabb::from_points(corners.map(|corner| self.map_point(corner, size))).unwrap_or(Aabb {
            min: self.translation,
            max: self.translation,
        })
    }

    /// Converts this local-to-world transform into a `duckx_geom::Affine` (`f64`) around `size`'s center.
    pub fn to_affine(self, size: Vec2) -> duckx_geom::Affine {
        let px = f64::from(size.x) * 0.5;
        let py = f64::from(size.y) * 0.5;
        duckx_geom::Affine::translate((
            px + f64::from(self.translation.x),
            py + f64::from(self.translation.y),
        )) * duckx_geom::Affine::rotate(f64::from(self.rotation))
            * duckx_geom::Affine::scale_non_uniform(
                f64::from(self.scale.x),
                f64::from(self.scale.y),
            )
            * duckx_geom::Affine::translate((-px, -py))
    }
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Axis-aligned map from world units to screen pixels: `screen = world * scale + translation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2 {
    pub scale: Vec2,
    pub translation: Vec2,
}

impl Affine2 {
    pub fn apply(self, point: Vec2) -> Vec2 {
        Vec2::new(
            point.x * self.scale.x + self.translation.x,
            point.y * self.scale.y + self.translation.y,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn identity_box_stays_at_the_local_origin() {
        let aabb = Transform2D::IDENTITY.world_aabb(Vec2::new(10.0, 20.0));
        assert_eq!(aabb.min, Vec2::new(0.0, 0.0));
        assert_eq!(aabb.max, Vec2::new(10.0, 20.0));
    }

    #[test]
    fn translation_shifts_the_box() {
        let transform = Transform2D {
            translation: Vec2::new(5.0, 6.0),
            ..Transform2D::IDENTITY
        };
        let aabb = transform.world_aabb(Vec2::new(10.0, 20.0));
        assert_eq!(aabb.min, Vec2::new(5.0, 6.0));
        assert_eq!(aabb.max, Vec2::new(15.0, 26.0));
        assert!(aabb.contains(Vec2::new(5.0, 6.0)));
    }

    #[test]
    fn unmap_vector_inverts_scale_and_rotation() {
        let scaled = Transform2D {
            scale: Vec2::new(2.0, 2.0),
            translation: Vec2::new(40.0, -8.0),
            ..Transform2D::IDENTITY
        };
        let world = Vec2::new(10.0, 0.0);
        assert_eq!(scaled.unmap_vector(world), Vec2::new(5.0, 0.0));
        assert_eq!(scaled.map_vector(scaled.unmap_vector(world)), world);

        let turned = Transform2D {
            rotation: std::f32::consts::FRAC_PI_2,
            ..Transform2D::IDENTITY
        };
        let local = turned.unmap_vector(Vec2::new(0.0, 10.0));
        near(local.x, 10.0);
        near(local.y, 0.0);
    }

    #[test]
    fn scale_grows_around_the_center() {
        let transform = Transform2D {
            scale: Vec2::new(2.0, 2.0),
            ..Transform2D::IDENTITY
        };
        let aabb = transform.world_aabb(Vec2::new(10.0, 10.0));
        assert_eq!(aabb.min, Vec2::new(-5.0, -5.0));
        assert_eq!(aabb.max, Vec2::new(15.0, 15.0));
    }

    #[test]
    fn quarter_turn_swaps_width_and_height() {
        let transform = Transform2D {
            rotation: std::f32::consts::FRAC_PI_2,
            ..Transform2D::IDENTITY
        };
        let aabb = transform.world_aabb(Vec2::new(2.0, 10.0));
        near(aabb.min.x, -4.0);
        near(aabb.min.y, 4.0);
        near(aabb.max.x, 6.0);
        near(aabb.max.y, 6.0);
        near(aabb.width(), 10.0);
        near(aabb.height(), 2.0);
    }

    #[test]
    fn to_affine_matches_map_point() {
        let transform = Transform2D {
            translation: Vec2::new(35.0, -18.0),
            rotation: 0.73,
            scale: Vec2::new(1.5, -0.75),
        };
        let size = Vec2::new(120.0, 80.0);
        let affine = transform.to_affine(size);
        for local in [
            Vec2::new(0.0, 0.0),
            Vec2::new(120.0, 80.0),
            Vec2::new(24.0, 61.0),
        ] {
            let expected = transform.map_point(local, size);
            let mapped = affine * duckx_geom::Point::new(f64::from(local.x), f64::from(local.y));
            near(mapped.x as f32, expected.x);
            near(mapped.y as f32, expected.y);
        }
    }
}
