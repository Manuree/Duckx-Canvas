//! Color Palette payload: fixed-size swatch card with HEX copy and hover inspection.

use std::sync::Arc;

use crate::data::payload::Rgba;

/// Single color swatch inside a [`ColorPalette`].
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSwatch {
    pub id: u64,
    pub name: Arc<str>,
    pub color: Rgba,
}

impl PaletteSwatch {
    /// Formats the swatch color as uppercase `#RRGGBB` (or `#RRGGBBAA` when translucent).
    pub fn hex_string(&self) -> String {
        let r = (self.color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (self.color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (self.color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
        let a = (self.color.a.clamp(0.0, 1.0) * 255.0).round() as u8;
        if a < 255 {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}")
        }
    }

    /// Returns a readable text color (white or dark ink) against this swatch fill.
    pub fn contrasting_text_color(&self) -> Rgba {
        let luminance =
            0.2126 * self.color.r + 0.7152 * self.color.g + 0.0722 * self.color.b;
        if luminance > 0.62 {
            Rgba::new(0.10, 0.11, 0.14, 0.92)
        } else {
            Rgba::new(1.0, 1.0, 1.0, 0.96)
        }
    }
}

/// Snapshot of a swatch used when constructing or cloning palette data.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteSwatchSeed {
    pub name: Arc<str>,
    pub color: Rgba,
}

/// Self-contained Color Palette card canvas object.
///
/// Card dimensions are derived automatically from the number of swatches
/// (`supports_resize() == false`).
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPalette {
    pub title: Arc<str>,
    pub swatches: Vec<PaletteSwatch>,
    pub next_swatch_id: u64,
    pub width: f32,
    pub height: f32,
    pub padding: f32,
    pub swatch_gap: f32,
    pub swatch_width: f32,
    pub swatch_height: f32,
    pub header_height: f32,
    pub corner_radius: f32,
    pub swatch_corner_radius: f32,
    pub title_font_size: f32,
    pub label_font_size: f32,
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPalette {
    pub const DEFAULT_TITLE: &'static str = "Color Palette";
    pub const DEFAULT_PADDING: f32 = 10.0;
    pub const DEFAULT_SWATCH_GAP: f32 = 5.0;
    pub const DEFAULT_SWATCH_WIDTH: f32 = 52.0;
    pub const DEFAULT_SWATCH_HEIGHT: f32 = 102.0;
    pub const DEFAULT_HEADER_HEIGHT: f32 = 28.0;
    pub const DEFAULT_CORNER_RADIUS: f32 = 12.0;
    pub const DEFAULT_SWATCH_CORNER_RADIUS: f32 = 6.0;
    pub const DEFAULT_TITLE_FONT_SIZE: f32 = 14.0;
    pub const DEFAULT_LABEL_FONT_SIZE: f32 = 10.0;
    pub const MIN_WIDTH: f32 = 140.0;
    pub const MAX_SWATCHES: usize = 16;

    /// Creates a new Color Palette card with 5 starter swatches.
    pub fn new() -> Self {
        let starter = [
            ("Lavender", Rgba::new(0.796, 0.651, 0.969, 1.0)),
            ("Rose", Rgba::new(0.953, 0.545, 0.659, 1.0)),
            ("Peach", Rgba::new(0.980, 0.702, 0.529, 1.0)),
            ("Mint", Rgba::new(0.651, 0.890, 0.631, 1.0)),
            ("Sky", Rgba::new(0.455, 0.780, 0.925, 1.0)),
        ];
        let mut palette = Self {
            title: Arc::from(Self::DEFAULT_TITLE),
            swatches: Vec::with_capacity(starter.len()),
            next_swatch_id: 1,
            width: 0.0,
            height: 0.0,
            padding: Self::DEFAULT_PADDING,
            swatch_gap: Self::DEFAULT_SWATCH_GAP,
            swatch_width: Self::DEFAULT_SWATCH_WIDTH,
            swatch_height: Self::DEFAULT_SWATCH_HEIGHT,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            swatch_corner_radius: Self::DEFAULT_SWATCH_CORNER_RADIUS,
            title_font_size: Self::DEFAULT_TITLE_FONT_SIZE,
            label_font_size: Self::DEFAULT_LABEL_FONT_SIZE,
        };
        for (name, color) in starter {
            palette.swatches.push(PaletteSwatch {
                id: palette.next_swatch_id,
                name: Arc::from(name),
                color,
            });
            palette.next_swatch_id += 1;
        }
        palette.recompute_size();
        palette
    }

    /// Creates a Color Palette card from an explicit title and swatch seeds.
    pub fn from_seeds(title: impl Into<Arc<str>>, seeds: Vec<PaletteSwatchSeed>) -> Self {
        let title_arc = title.into();
        let normalized = if title_arc.trim().is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            title_arc
        };
        let mut palette = Self {
            title: normalized,
            swatches: Vec::new(),
            next_swatch_id: 1,
            width: 0.0,
            height: 0.0,
            padding: Self::DEFAULT_PADDING,
            swatch_gap: Self::DEFAULT_SWATCH_GAP,
            swatch_width: Self::DEFAULT_SWATCH_WIDTH,
            swatch_height: Self::DEFAULT_SWATCH_HEIGHT,
            header_height: Self::DEFAULT_HEADER_HEIGHT,
            corner_radius: Self::DEFAULT_CORNER_RADIUS,
            swatch_corner_radius: Self::DEFAULT_SWATCH_CORNER_RADIUS,
            title_font_size: Self::DEFAULT_TITLE_FONT_SIZE,
            label_font_size: Self::DEFAULT_LABEL_FONT_SIZE,
        };
        for seed in seeds.into_iter().take(Self::MAX_SWATCHES) {
            let name = if seed.name.trim().is_empty() {
                Arc::from("Color")
            } else {
                seed.name
            };
            palette.swatches.push(PaletteSwatch {
                id: palette.next_swatch_id,
                name,
                color: seed.color,
            });
            palette.next_swatch_id += 1;
        }
        palette.recompute_size();
        palette
    }

    /// Recomputes `width` and `height` from the current swatch count and metrics.
    pub fn recompute_size(&mut self) {
        let count = self.swatches.len().max(1) as f32;
        let swatches_w =
            count * self.swatch_width + (count - 1.0).max(0.0) * self.swatch_gap;
        self.width = (self.padding * 2.0 + swatches_w).max(Self::MIN_WIDTH);
        self.height = self.padding * 2.0 + self.header_height + self.swatch_height;
    }

    /// Local `(x, y, w, h)` of the header title area.
    pub fn title_rect(&self) -> (f32, f32, f32, f32) {
        (
            self.padding,
            self.padding,
            (self.width - self.padding * 2.0).max(40.0),
            (self.header_height - 4.0).max(20.0),
        )
    }

    /// Local `(x, y, w, h)` of the `index`-th swatch.
    pub fn swatch_rect(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        if index >= self.swatches.len() {
            return None;
        }
        let x = self.padding + index as f32 * (self.swatch_width + self.swatch_gap);
        let y = self.padding + self.header_height;
        Some((x, y, self.swatch_width, self.swatch_height))
    }

    /// Returns the swatch index at `(local_x, local_y)`, if any.
    pub fn swatch_index_at(&self, local_x: f32, local_y: f32) -> Option<usize> {
        for i in 0..self.swatches.len() {
            if let Some((x, y, w, h)) = self.swatch_rect(i)
                && local_x >= x
                && local_x <= x + w
                && local_y >= y
                && local_y <= y + h
            {
                return Some(i);
            }
        }
        None
    }

    /// Adds a swatch (if below `MAX_SWATCHES`), recomputes size, and returns its new `id`.
    pub fn add_swatch(&mut self, name: impl Into<Arc<str>>, color: Rgba) -> Option<u64> {
        if self.swatches.len() >= Self::MAX_SWATCHES {
            return None;
        }
        let id = self.next_swatch_id;
        self.next_swatch_id += 1;
        let name_arc = name.into();
        let normalized = if name_arc.trim().is_empty() {
            Arc::from(format!("Color {}", self.swatches.len() + 1))
        } else {
            name_arc
        };
        self.swatches.push(PaletteSwatch {
            id,
            name: normalized,
            color,
        });
        self.recompute_size();
        Some(id)
    }

    /// Removes the swatch with `id`. Returns `true` if found and removed.
    pub fn remove_swatch(&mut self, id: u64) -> bool {
        let before = self.swatches.len();
        self.swatches.retain(|s| s.id != id);
        if self.swatches.len() != before {
            self.recompute_size();
            true
        } else {
            false
        }
    }

    /// Updates a swatch's name and/or color by `id`. Returns `true` if anything changed.
    pub fn update_swatch(
        &mut self,
        id: u64,
        name: Option<Arc<str>>,
        color: Option<Rgba>,
    ) -> bool {
        let Some(swatch) = self.swatches.iter_mut().find(|s| s.id == id) else {
            return false;
        };
        let mut changed = false;
        if let Some(new_name) = name {
            let trimmed = new_name.trim();
            let normalized: Arc<str> = if trimmed.is_empty() {
                Arc::from("Color")
            } else {
                Arc::from(trimmed)
            };
            if swatch.name != normalized {
                swatch.name = normalized;
                changed = true;
            }
        }
        if let Some(new_color) = color
            && swatch.color != new_color
        {
            swatch.color = new_color;
            changed = true;
        }
        changed
    }

    /// Reorders a swatch from `from` index to `to` index.
    pub fn reorder_swatch(&mut self, from: usize, to: usize) -> bool {
        if from >= self.swatches.len() || to >= self.swatches.len() || from == to {
            return false;
        }
        let item = self.swatches.remove(from);
        self.swatches.insert(to, item);
        true
    }

    /// Moves the swatch with `swatch_id` to insertion slot `to_index` (`0..=swatches.len()`).
    pub fn move_swatch_to_index(&mut self, swatch_id: u64, to_index: usize) -> bool {
        let Some(from_index) = self.swatches.iter().position(|s| s.id == swatch_id) else {
            return false;
        };
        let mut insert_at = to_index;
        if insert_at > from_index {
            insert_at -= 1;
        }
        insert_at = insert_at.min(self.swatches.len().saturating_sub(1));
        if from_index == insert_at {
            return false;
        }
        let swatch = self.swatches.remove(from_index);
        self.swatches.insert(insert_at, swatch);
        true
    }

    /// Updates the palette title. Returns `true` if changed.
    pub fn set_title(&mut self, title: impl Into<Arc<str>>) -> bool {
        let t = title.into();
        let trimmed = t.trim();
        let normalized: Arc<str> = if trimmed.is_empty() {
            Arc::from(Self::DEFAULT_TITLE)
        } else {
            Arc::from(trimmed)
        };
        if self.title == normalized {
            return false;
        }
        self.title = normalized;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Payload;

    #[test]
    fn color_palette_default_and_mutations() {
        let mut pal = ColorPalette::new();
        assert_eq!(pal.swatches.len(), 5);
        assert_eq!(pal.width, 300.0);
        assert_eq!(pal.height, 150.0);
        assert_eq!(pal.swatches[0].hex_string(), "#CBA6F7");
        let initial_w = pal.width;
        let initial_h = pal.height;

        let new_id = pal
            .add_swatch("Accent Gold", Rgba::new(1.0, 0.8, 0.2, 1.0))
            .expect("add swatch");
        assert_eq!(pal.swatches.len(), 6);
        assert!(pal.width > initial_w);
        assert_eq!(pal.height, initial_h);

        assert!(pal.update_swatch(new_id, Some(Arc::from("Gold")), None));
        assert_eq!(pal.swatches.last().unwrap().name.as_ref(), "Gold");

        assert!(pal.remove_swatch(new_id));
        assert_eq!(pal.swatches.len(), 5);
        assert_eq!(pal.width, initial_w);

        let payload = Payload::ColorPalette(pal);
        assert!(!payload.supports_resize());
        assert!(!payload.supports_rotation());
        assert!(payload.dimension_axes().is_none());
    }

    #[test]
    fn color_palette_exposes_per_swatch_color_sockets() {
        use crate::data::{Document, SocketDir, SocketKey, SocketType};
        use crate::math::Transform2D;

        let mut doc = Document::new();
        let pal = ColorPalette::new();
        let expected: Vec<Rgba> = pal.swatches.iter().map(|s| s.color).collect();
        let id = doc
            .add_color_palette("Palette", pal, Transform2D::IDENTITY, None)
            .expect("add palette");

        let sockets = doc.object_sockets(id);
        assert_eq!(sockets.len(), 5);
        for (i, def) in sockets.iter().enumerate() {
            assert_eq!(def.dir, SocketDir::Out);
            assert_eq!(def.ty, SocketType::Color);
            assert_eq!(def.key, SocketKey::PALETTE_COLORS[i]);
            assert_eq!(doc.eval_color_output(id, def.key), Some(expected[i]));
        }
        assert!(sockets.iter().all(|s| s.ty != SocketType::Text));
    }

    #[test]
    fn move_swatch_to_index_and_rename_behave_cleanly() {
        let mut pal = ColorPalette::new();
        let ids: Vec<u64> = pal.swatches.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 5);

        // No-op when inserting at current slot or immediately after it.
        assert!(!pal.move_swatch_to_index(ids[1], 1));
        assert!(!pal.move_swatch_to_index(ids[1], 2));
        // Unknown id returns false.
        assert!(!pal.move_swatch_to_index(9999, 0));

        // Move right: [0,1,2,3,4] -> move id[1] to slot 4 => [0,2,3,1,4].
        assert!(pal.move_swatch_to_index(ids[1], 4));
        assert_eq!(
            pal.swatches.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![ids[0], ids[2], ids[3], ids[1], ids[4]]
        );

        // Move left: move id[1] (now at 3) to slot 0 => [1,0,2,3,4].
        assert!(pal.move_swatch_to_index(ids[1], 0));
        assert_eq!(
            pal.swatches.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![ids[1], ids[0], ids[2], ids[3], ids[4]]
        );

        // Clamping beyond len moves to the end.
        assert!(pal.move_swatch_to_index(ids[1], 99));
        assert_eq!(
            pal.swatches.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![ids[0], ids[2], ids[3], ids[4], ids[1]]
        );

        // Rename trims whitespace, supports UTF-8/Thai, and falls back on empty.
        assert!(pal.update_swatch(ids[0], Some(Arc::from("  สีม่วงพาสเทล  ")), None));
        assert_eq!(pal.swatches[0].name.as_ref(), "สีม่วงพาสเทล");
        assert!(!pal.update_swatch(ids[0], Some(Arc::from("สีม่วงพาสเทล")), None));
        assert!(pal.update_swatch(ids[0], Some(Arc::from("   ")), None));
        assert_eq!(pal.swatches[0].name.as_ref(), "Color");
    }
}

