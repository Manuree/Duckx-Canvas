//! Convert canvas [`Text`] objects into editable glyph outline [`VectorPath`]s.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{CacheKey, CacheKeyFlags};
use duckx_core::{Aabb, Document, ObjectId, Payload, Rgba, Text, Transform2D, Vec2, VectorPath};
use duckx_geom::{Affine, BezPath, FillRule, PathData, Point};
use swash::zeno::Command;

use crate::rasterize::RasterTextFont;
use crate::text_engine::{build_text_buffer, with_text_engine};

/// One cached local-space glyph (or strikethrough) vector outline with its color and bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedTextGlyph {
    pub color: Rgba,
    pub bounds: Aabb,
    pub path: PathData,
}

/// Cached per-glyph vector outlines for one [`Text`] object in local box space.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedTextOutlines {
    pub glyphs: Vec<CachedTextGlyph>,
    pub has_non_vector_glyphs: bool,
}

/// Generation-keyed cache of local-space vector glyph outlines for live canvas [`Text`].
///
/// Built lazily when a [`Text`] object exceeds the vector LOD screen-pixel threshold and
/// reused across viewport pan/zoom until the object's generation changes.
#[derive(Debug, Default)]
pub struct TextOutlineCache {
    entries: HashMap<(ObjectId, u64), Arc<CachedTextOutlines>>,
    builds: u64,
}

impl TextOutlineCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn build_count(&self) -> u64 {
        self.builds
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Drops cached entries for deleted objects or superseded generations.
    pub fn retain_live(&mut self, document: &Document) {
        self.entries.retain(|&(id, generation), _| {
            document
                .object(id)
                .is_some_and(|object| object.generation() == generation)
        });
    }

    /// Returns cached per-glyph vector outlines for `id` when already cached or when the
    /// text engine is already initialized, returning `None` without blocking otherwise.
    pub fn outlines_if_ready(
        &mut self,
        document: &Document,
        id: ObjectId,
        default_font_family: &str,
        extra_fonts: &[RasterTextFont],
    ) -> Option<Arc<CachedTextOutlines>> {
        let object = document.object(id)?;
        let key = (id, object.generation());
        if let Some(entry) = self.entries.get(&key) {
            return Some(Arc::clone(entry));
        }
        if !crate::text_engine::is_text_engine_ready() {
            return None;
        }
        self.outlines(document, id, default_font_family, extra_fonts)
    }

    /// Returns cached per-glyph vector outlines for `id`, building them on a cache miss.
    pub fn outlines(
        &mut self,
        document: &Document,
        id: ObjectId,
        default_font_family: &str,
        extra_fonts: &[RasterTextFont],
    ) -> Option<Arc<CachedTextOutlines>> {
        let object = document.object(id)?;
        let Payload::Text(text) = document.payload(object.payload())? else {
            return None;
        };
        let key = (id, object.generation());
        if let Some(entry) = self.entries.get(&key) {
            return Some(Arc::clone(entry));
        }
        let built = Arc::new(build_cached_text_outlines(
            &text,
            default_font_family,
            extra_fonts,
        ));
        self.builds += 1;
        self.entries.insert(key, Arc::clone(&built));
        Some(built)
    }
}

/// Result of converting a text object into editable [`VectorPath`] items.
#[derive(Clone, Debug, PartialEq)]
pub struct TextVectorImport {
    pub items: Vec<(String, VectorPath, Transform2D)>,
    pub skipped: Vec<String>,
}

/// Converts a text payload into editable glyph-outline paths in the text's local box,
/// then maps them into world space with `transform` (same placement contract as SVG → Paths).
///
/// Rich-text spans with different colors are split into separate paths.
pub fn text_to_vector_in_world(
    text: &Text,
    transform: Transform2D,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<TextVectorImport, String> {
    text_to_vector_in_world_opts(text, transform, default_font_family, extra_fonts, true)
}

/// Converts a text payload into editable glyph-outline paths in world space, with control
/// over whether distinct rich-text span colors are split into separate [`VectorPath`]s.
pub fn text_to_vector_in_world_opts(
    text: &Text,
    transform: Transform2D,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
    split_by_color: bool,
) -> Result<TextVectorImport, String> {
    text_to_vector_in_world_with_options(
        text,
        transform,
        default_font_family,
        extra_fonts,
        split_by_color,
        false,
    )
}

/// Converts a text payload into editable vector paths in world space, optionally including
/// the text box's background fill/border as the back-most path (`"Text Background"`).
pub fn text_to_vector_in_world_with_options(
    text: &Text,
    transform: Transform2D,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
    split_by_color: bool,
    include_background: bool,
) -> Result<TextVectorImport, String> {
    let local = text_to_vector_local_with_options(
        text,
        default_font_family,
        extra_fonts,
        split_by_color,
        include_background,
    )?;
    let world_affine = transform.to_affine(Vec2::new(text.width, text.height));
    Ok(map_import_to_world(local, world_affine))
}

/// Converts a text payload into editable glyph-outline paths in local box space
/// (origin at the text box top-left, y down), splitting distinct span colors.
pub fn text_to_vector_local(
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<TextVectorImport, String> {
    text_to_vector_local_opts(text, default_font_family, extra_fonts, true)
}

/// Converts a text payload into editable glyph-outline paths in local box space
/// using the shared `cosmic-text` engine (`build_text_buffer` + `Hinting::Disabled`).
pub fn text_to_vector_local_opts(
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
    split_by_color: bool,
) -> Result<TextVectorImport, String> {
    text_to_vector_local_with_options(
        text,
        default_font_family,
        extra_fonts,
        split_by_color,
        false,
    )
}

/// Converts a text payload into editable vector paths in local box space, optionally
/// including the text box's background fill/border as the back-most path (`"Text Background"`).
///
/// When `include_background` is `true` and the text has a visible fill or border stroke,
/// empty or non-outlineable text still produces the background rectangle path.
pub fn text_to_vector_local_with_options(
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
    split_by_color: bool,
    include_background: bool,
) -> Result<TextVectorImport, String> {
    let bg_item = if include_background {
        text_background_path(text)
            .map(|path| ("Text Background".to_string(), path, Transform2D::IDENTITY))
    } else {
        None
    };

    if text.content.trim().is_empty() {
        if let Some(bg) = bg_item {
            return Ok(TextVectorImport {
                items: vec![bg],
                skipped: Vec::new(),
            });
        }
        return Err("Text is empty".to_string());
    }
    let font_size = text.font_size.max(1.0);
    let pad_x = text.padding.max(0.0);
    let pad_y = text.padding.max(0.0) * 0.6;
    let runs = text.resolved_runs();
    if runs.is_empty() {
        if let Some(bg) = bg_item {
            return Ok(TextVectorImport {
                items: vec![bg],
                skipped: Vec::new(),
            });
        }
        return Err("Text has no style runs".to_string());
    }

    with_text_engine(extra_fonts, |font_system, swash_cache| {
        let buffer = build_text_buffer(font_system, text, default_font_family);

        // Color buckets keep insertion order for stable undo/redo selection.
        let mut buckets: Vec<ColorBucket> = Vec::new();
        let mut skipped = Vec::new();
        let mut outlined = 0usize;
        let strike_thickness = (font_size * 0.06).max(0.75);

        for run in buffer.layout_runs() {
            let mut strike_span: Option<(usize, f32, f32, f32)> = None;

            for glyph in run.glyphs {
                let run_style = runs.get(glyph.metadata);
                let color = if split_by_color {
                    run_style.map(|r| r.color).unwrap_or(text.color)
                } else {
                    text.color
                };
                match glyph_outline_bezpath(
                    font_system,
                    swash_cache,
                    glyph,
                    pad_x,
                    pad_y,
                    run.line_y,
                ) {
                    GlyphOutlineOutcome::Outline(bez) => {
                        extend_bezpath(&mut bucket_mut(&mut buckets, color).bez, &bez);
                        outlined += 1;
                    }
                    GlyphOutlineOutcome::Empty => {
                        push_skip_unique(&mut skipped, "glyph outline produced empty path");
                    }
                    GlyphOutlineOutcome::Missing => {
                        push_skip_unique(
                            &mut skipped,
                            "glyph without vector outline skipped (bitmap/color emoji)",
                        );
                    }
                }

                if run_style.is_some_and(|r| r.strikethrough) {
                    let gx0 = pad_x + glyph.x;
                    let gx1 = gx0 + glyph.w.max(0.0);
                    let mid_y = pad_y + run.line_y - font_size * 0.3;
                    match &mut strike_span {
                        Some((meta, min_x, max_x, y)) if *meta == glyph.metadata => {
                            *min_x = min_x.min(gx0);
                            *max_x = max_x.max(gx1);
                            *y = mid_y;
                        }
                        Some((meta, min_x, max_x, y)) => {
                            let prev_color = if split_by_color {
                                runs.get(*meta).map(|r| r.color).unwrap_or(text.color)
                            } else {
                                text.color
                            };
                            if let Some(strike_bez) =
                                strike_rect_bezpath(*min_x, *max_x, *y, strike_thickness)
                            {
                                extend_bezpath(
                                    &mut bucket_mut(&mut buckets, prev_color).bez,
                                    &strike_bez,
                                );
                            }
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                        None => {
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                    }
                } else if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                    let prev_color = if split_by_color {
                        runs.get(meta).map(|r| r.color).unwrap_or(text.color)
                    } else {
                        text.color
                    };
                    if let Some(strike_bez) = strike_rect_bezpath(min_x, max_x, y, strike_thickness)
                    {
                        extend_bezpath(&mut bucket_mut(&mut buckets, prev_color).bez, &strike_bez);
                    }
                }
            }

            if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                let prev_color = if split_by_color {
                    runs.get(meta).map(|r| r.color).unwrap_or(text.color)
                } else {
                    text.color
                };
                if let Some(strike_bez) = strike_rect_bezpath(min_x, max_x, y, strike_thickness) {
                    extend_bezpath(&mut bucket_mut(&mut buckets, prev_color).bez, &strike_bez);
                }
            }
        }

        if outlined == 0 && buckets.iter().all(|b| b.bez.is_empty()) {
            if let Some(bg) = bg_item {
                return Ok(TextVectorImport {
                    items: vec![bg],
                    skipped,
                });
            }
            return Err(if skipped.is_empty() {
                "No outlineable glyphs found".to_string()
            } else {
                format!(
                    "No outlineable glyphs found ({})",
                    skipped.first().map(String::as_str).unwrap_or("skipped")
                )
            });
        }

        let url = text.url.clone();
        let mut glyph_items = Vec::with_capacity(buckets.len());
        for (ordinal, bucket) in buckets.into_iter().enumerate() {
            let geom = PathData::from_bezpath(&bucket.bez, FillRule::NonZero);
            if !geom.is_valid() {
                push_skip_unique(&mut skipped, "invalid outline geometry skipped");
                continue;
            }
            let mut path = VectorPath::from_geometry(geom);
            path.fill = Some(duckx_core::Paint::Solid(bucket.color));
            path.stroke = duckx_core::Paint::TRANSPARENT;
            path.stroke_width = 0.0;
            path.url = url.clone();
            glyph_items.push((
                format!("Text Outline {}", ordinal + 1),
                path,
                Transform2D::IDENTITY,
            ));
        }

        if glyph_items.is_empty() {
            if let Some(bg) = bg_item {
                return Ok(TextVectorImport {
                    items: vec![bg],
                    skipped,
                });
            }
            return Err("No valid outline paths produced".to_string());
        }
        if glyph_items.len() == 1 {
            glyph_items[0].0 = "Text Outline".to_string();
        }

        let mut items = Vec::with_capacity(glyph_items.len() + usize::from(bg_item.is_some()));
        if let Some(bg) = bg_item {
            items.push(bg);
        }
        items.extend(glyph_items);

        Ok(TextVectorImport { items, skipped })
    })?
}

/// Builds a local-space rounded-rectangle [`VectorPath`] matching a [`Text`] box's
/// background fill and border stroke. Returns `None` when both are transparent.
///
/// Solid text borders are rendered inset inside the box (`StrokeAlign::Inner`), while
/// dashed text borders are rendered centered on the box edge (`StrokeAlign::Center`).
pub fn text_background_path(text: &Text) -> Option<VectorPath> {
    let has_fill = text.fill.a > 0.001;
    let has_stroke = text.stroke_width > 0.0 && text.stroke.a > 0.001;
    if !has_fill && !has_stroke {
        return None;
    }
    let width = text.width.abs().max(0.5);
    let height = text.height.abs().max(0.5);
    let mut path = VectorPath::rectangle(width, height, text.corner_radius);
    path.fill = Some(duckx_core::Paint::Solid(if has_fill {
        text.fill
    } else {
        Rgba::TRANSPARENT
    }));
    if has_stroke {
        path.stroke = duckx_core::Paint::Solid(text.stroke);
        path.stroke_width = text.stroke_width;
        path.border_dashed = text.border_dashed;
        path.border_dash_length = text.border_dash_length;
        path.border_dash_gap = text.border_dash_gap;
        path.stroke_align = if text.border_dashed {
            duckx_geom::StrokeAlign::Center
        } else {
            duckx_geom::StrokeAlign::Inner
        };
    } else {
        path.stroke = duckx_core::Paint::TRANSPARENT;
        path.stroke_width = 0.0;
    }
    path.url = text.url.clone();
    Some(path)
}

enum GlyphOutlineOutcome {
    Outline(BezPath),
    Empty,
    Missing,
}

fn glyph_outline_bezpath(
    font_system: &mut cosmic_text::FontSystem,
    swash_cache: &mut cosmic_text::SwashCache,
    glyph: &cosmic_text::LayoutGlyph,
    pad_x: f32,
    pad_y: f32,
    line_y: f32,
) -> GlyphOutlineOutcome {
    // Logical pen position (no pixel snap). cosmic-text documents this for
    // vectorial use; `physical()` integer bins shrink inter-glyph gaps.
    let origin_x = pad_x + glyph.x + glyph.font_size * glyph.x_offset;
    let origin_y = pad_y + line_y + glyph.y - glyph.font_size * glyph.y_offset;
    let mut flags = glyph.cache_key_flags;
    flags.insert(CacheKeyFlags::DISABLE_HINTING);
    let (cache_key, _, _) = CacheKey::new(
        glyph.font_id,
        glyph.glyph_id,
        glyph.font_size,
        (0.0, 0.0),
        glyph.font_weight,
        flags,
    );
    match swash_cache.get_outline_commands(font_system, cache_key) {
        Some(commands) if !commands.is_empty() => {
            let bez = commands_to_bezpath(commands, f64::from(origin_x), f64::from(origin_y));
            if bez.is_empty() {
                GlyphOutlineOutcome::Empty
            } else {
                GlyphOutlineOutcome::Outline(bez)
            }
        }
        _ => GlyphOutlineOutcome::Missing,
    }
}

fn push_cached_bezpath(glyphs: &mut Vec<CachedTextGlyph>, color: Rgba, bez: &BezPath) {
    let path = PathData::from_bezpath(bez, FillRule::NonZero);
    if path.is_valid()
        && let Some(rect) = path.control_bounds()
    {
        glyphs.push(CachedTextGlyph {
            color,
            bounds: Aabb {
                min: Vec2::new(rect.x0 as f32, rect.y0 as f32),
                max: Vec2::new(rect.x1 as f32, rect.y1 as f32),
            },
            path,
        });
    }
}

fn build_cached_text_outlines(
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> CachedTextOutlines {
    if text.content.trim().is_empty() {
        return CachedTextOutlines {
            glyphs: Vec::new(),
            has_non_vector_glyphs: false,
        };
    }
    let font_size = text.font_size.max(1.0);
    let pad_x = text.padding.max(0.0);
    let pad_y = text.padding.max(0.0) * 0.6;
    let runs = text.resolved_runs();
    if runs.is_empty() {
        return CachedTextOutlines {
            glyphs: Vec::new(),
            has_non_vector_glyphs: false,
        };
    }

    let Ok(built) = with_text_engine(extra_fonts, |font_system, swash_cache| {
        let buffer = build_text_buffer(font_system, text, default_font_family);
        let mut glyphs = Vec::new();
        let mut has_non_vector_glyphs = false;
        let strike_thickness = (font_size * 0.06).max(0.75);

        for run in buffer.layout_runs() {
            let mut strike_span: Option<(usize, f32, f32, f32)> = None;

            for glyph in run.glyphs {
                let run_style = runs.get(glyph.metadata);
                let color = run_style.map(|r| r.color).unwrap_or(text.color);
                let is_whitespace = run.text.get(glyph.start..glyph.end).is_some_and(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_whitespace() || c.is_control())
                });

                match glyph_outline_bezpath(
                    font_system,
                    swash_cache,
                    glyph,
                    pad_x,
                    pad_y,
                    run.line_y,
                ) {
                    GlyphOutlineOutcome::Outline(bez) => {
                        push_cached_bezpath(&mut glyphs, color, &bez);
                    }
                    GlyphOutlineOutcome::Empty | GlyphOutlineOutcome::Missing => {
                        if !is_whitespace {
                            has_non_vector_glyphs = true;
                        }
                    }
                }

                if run_style.is_some_and(|r| r.strikethrough) {
                    let gx0 = pad_x + glyph.x;
                    let gx1 = gx0 + glyph.w.max(0.0);
                    let mid_y = pad_y + run.line_y - font_size * 0.3;
                    match &mut strike_span {
                        Some((meta, min_x, max_x, y)) if *meta == glyph.metadata => {
                            *min_x = min_x.min(gx0);
                            *max_x = max_x.max(gx1);
                            *y = mid_y;
                        }
                        Some((meta, min_x, max_x, y)) => {
                            let prev_color = runs.get(*meta).map(|r| r.color).unwrap_or(text.color);
                            if let Some(strike_bez) =
                                strike_rect_bezpath(*min_x, *max_x, *y, strike_thickness)
                            {
                                push_cached_bezpath(&mut glyphs, prev_color, &strike_bez);
                            }
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                        None => {
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                    }
                } else if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                    let prev_color = runs.get(meta).map(|r| r.color).unwrap_or(text.color);
                    if let Some(strike_bez) = strike_rect_bezpath(min_x, max_x, y, strike_thickness)
                    {
                        push_cached_bezpath(&mut glyphs, prev_color, &strike_bez);
                    }
                }
            }

            if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                let prev_color = runs.get(meta).map(|r| r.color).unwrap_or(text.color);
                if let Some(strike_bez) = strike_rect_bezpath(min_x, max_x, y, strike_thickness) {
                    push_cached_bezpath(&mut glyphs, prev_color, &strike_bez);
                }
            }
        }

        CachedTextOutlines {
            glyphs,
            has_non_vector_glyphs,
        }
    }) else {
        return CachedTextOutlines {
            glyphs: Vec::new(),
            has_non_vector_glyphs: true,
        };
    };

    built
}

struct ColorBucket {
    color: Rgba,
    bez: BezPath,
}

fn bucket_mut(buckets: &mut Vec<ColorBucket>, color: Rgba) -> &mut ColorBucket {
    if let Some(idx) = buckets.iter().position(|b| color_eq(b.color, color)) {
        return &mut buckets[idx];
    }
    buckets.push(ColorBucket {
        color,
        bez: BezPath::new(),
    });
    buckets.last_mut().expect("just pushed")
}

fn color_eq(a: Rgba, b: Rgba) -> bool {
    (a.r - b.r).abs() < 1e-4
        && (a.g - b.g).abs() < 1e-4
        && (a.b - b.b).abs() < 1e-4
        && (a.a - b.a).abs() < 1e-4
}

fn extend_bezpath(dst: &mut BezPath, src: &BezPath) {
    for el in src.elements() {
        dst.push(*el);
    }
}

fn commands_to_bezpath(commands: &[Command], origin_x: f64, origin_y: f64) -> BezPath {
    let mut bez = BezPath::new();
    let map = |p: swash::zeno::Point| {
        // Font outlines are y-up; canvas local space is y-down.
        Point::new(origin_x + f64::from(p.x), origin_y - f64::from(p.y))
    };
    for cmd in commands {
        match *cmd {
            Command::MoveTo(p) => bez.move_to(map(p)),
            Command::LineTo(p) => bez.line_to(map(p)),
            Command::QuadTo(c, p) => bez.quad_to(map(c), map(p)),
            Command::CurveTo(c1, c2, p) => bez.curve_to(map(c1), map(c2), map(p)),
            Command::Close => bez.close_path(),
        }
    }
    bez
}

fn strike_rect_bezpath(x0: f32, x1: f32, mid_y: f32, thickness: f32) -> Option<BezPath> {
    let left = x0.min(x1);
    let right = x0.max(x1);
    if right - left < 0.25 {
        return None;
    }
    let half = thickness * 0.5;
    let top = mid_y - half;
    let bottom = mid_y + half;
    let mut bez = BezPath::new();
    bez.move_to(Point::new(f64::from(left), f64::from(top)));
    bez.line_to(Point::new(f64::from(right), f64::from(top)));
    bez.line_to(Point::new(f64::from(right), f64::from(bottom)));
    bez.line_to(Point::new(f64::from(left), f64::from(bottom)));
    bez.close_path();
    Some(bez)
}

fn map_import_to_world(mut imported: TextVectorImport, world_affine: Affine) -> TextVectorImport {
    for (_, path, transform) in &mut imported.items {
        let geom = path.geometry.transformed(world_affine);
        path.geometry = geom;
        let shift = path.shift_to_origin();
        *transform = Transform2D {
            translation: shift,
            ..Transform2D::IDENTITY
        };
    }
    imported
}

fn push_skip_unique(skipped: &mut Vec<String>, reason: &str) {
    if !skipped.iter().any(|s| s == reason) {
        skipped.push(reason.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::TextSpan;

    fn sample_text(content: &str) -> Text {
        let mut text = Text::new(content);
        text.width = 400.0;
        text.height = 120.0;
        text.font_size = 48.0;
        text.line_height = 56.0;
        text
    }

    #[test]
    fn outlines_ascii_letter_with_closed_contours() {
        let text = sample_text("A");
        let imported = text_to_vector_local(&text, "sans-serif", &[]).expect("outline A");
        assert_eq!(imported.items.len(), 1);
        let path = &imported.items[0].1;
        assert!(path.is_valid());
        assert!(
            path.geometry.subpaths.len() >= 1,
            "expected at least one contour"
        );
        assert!(path.geometry.subpaths.iter().all(|sp| sp.closed));
        assert_eq!(path.fill, Some(duckx_core::Paint::Solid(text.color)));
    }

    #[test]
    fn outlines_letter_o_keeps_hole_contours() {
        let text = sample_text("O");
        let imported = text_to_vector_local(&text, "sans-serif", &[]).expect("outline O");
        let path = &imported.items[0].1;
        assert!(
            path.geometry.subpaths.len() >= 2,
            "O should have outer + inner contours, got {}",
            path.geometry.subpaths.len()
        );
    }

    #[test]
    fn multi_color_spans_split_into_separate_paths() {
        let mut text = sample_text("AB");
        text.spans = vec![TextSpan {
            start: 1,
            end: 2,
            color: Some(Rgba::new(1.0, 0.0, 0.0, 1.0)),
            weight: None,
            italic: None,
            strikethrough: None,
        }];
        let imported = text_to_vector_local(&text, "sans-serif", &[]).expect("outline AB");
        assert!(
            imported.items.len() >= 2,
            "expected color split, got {} item(s)",
            imported.items.len()
        );
        let fills: Vec<_> = imported
            .items
            .iter()
            .filter_map(|(_, p, _)| p.fill.as_ref().map(duckx_core::Paint::representative_rgba))
            .collect();
        assert!(fills.iter().any(|c| color_eq(*c, text.color)));
        assert!(
            fills
                .iter()
                .any(|c| color_eq(*c, Rgba::new(1.0, 0.0, 0.0, 1.0)))
        );
    }

    #[test]
    fn thai_sample_produces_valid_outlines() {
        let text = sample_text("อ");
        let imported = text_to_vector_local(&text, "sans-serif", &[]);
        // System fonts vary; accept either a valid outline or a clear empty-outline error.
        match imported {
            Ok(result) => {
                assert!(!result.items.is_empty());
                assert!(result.items.iter().all(|(_, p, _)| p.is_valid()));
            }
            Err(err) => {
                assert!(
                    err.contains("outline") || err.contains("empty") || err.contains("glyph"),
                    "unexpected error: {err}"
                );
            }
        }
    }

    #[test]
    fn empty_text_is_rejected() {
        let text = sample_text("   ");
        let err = text_to_vector_local(&text, "sans-serif", &[]).unwrap_err();
        assert!(err.to_lowercase().contains("empty"));
    }

    #[test]
    fn world_transform_shifts_paths_into_place() {
        let text = sample_text("A");
        let transform = Transform2D {
            translation: Vec2::new(100.0, 50.0),
            ..Transform2D::IDENTITY
        };
        let imported =
            text_to_vector_in_world(&text, transform, "sans-serif", &[]).expect("world outline");
        assert_eq!(imported.items.len(), 1);
        let (_, path, xf) = &imported.items[0];
        assert!(path.is_valid());
        // After shift_to_origin, translation should land near the text's world box.
        assert!(
            xf.translation.x > 50.0 && xf.translation.y > 0.0,
            "unexpected translation {:?}",
            xf.translation
        );
    }

    #[test]
    fn outline_width_tracks_layout_advances_not_pixel_bins() {
        // Two wide glyphs: integer snapping of pen positions would accumulate error.
        let text = sample_text("MMMM");
        let imported = text_to_vector_local(&text, "sans-serif", &[]).expect("outline MMMM");
        let path = &imported.items[0].1;
        let bounds = path
            .geometry
            .tight_bounds()
            .or_else(|| path.geometry.control_bounds())
            .expect("bounds");
        let ink_w = (bounds.x1 - bounds.x0) as f32;
        // With padding 2 on each side of a 400-wide box, layout width should be close to ink.
        // Pixel-binned placement used to shrink this noticeably below the shaped advance span.
        assert!(
            ink_w > text.font_size * 2.5,
            "outline too narrow for 4 Ms: ink_w={ink_w}, font_size={}",
            text.font_size
        );
    }

    #[test]
    fn split_by_color_false_merges_into_single_path_and_respects_kerning_and_spacing() {
        let mut text = sample_text("AB");
        text.spans = vec![TextSpan {
            start: 1,
            end: 2,
            color: Some(Rgba::new(1.0, 0.0, 0.0, 1.0)),
            weight: None,
            italic: None,
            strikethrough: None,
        }];
        let merged = text_to_vector_local_opts(&text, "sans-serif", &[], false).expect("merged AB");
        assert_eq!(merged.items.len(), 1);
        assert_eq!(merged.items[0].1.fill, Some(duckx_core::Paint::Solid(text.color)));

        let mut kern_on = sample_text("AVATAR");
        kern_on.kerning = true;
        let mut kern_off = sample_text("AVATAR");
        kern_off.kerning = false;
        let w_on = text_to_vector_local(&kern_on, "sans-serif", &[])
            .unwrap()
            .items[0]
            .1
            .geometry
            .tight_bounds()
            .unwrap();
        let w_off = text_to_vector_local(&kern_off, "sans-serif", &[])
            .unwrap()
            .items[0]
            .1
            .geometry
            .tight_bounds()
            .unwrap();
        assert!(w_on.x1 - w_on.x0 <= w_off.x1 - w_off.x0);

        let mut spaced = sample_text("AB");
        spaced.letter_spacing = 24.0;
        let b_plain = text_to_vector_local(&sample_text("AB"), "sans-serif", &[])
            .unwrap()
            .items[0]
            .1
            .geometry
            .tight_bounds()
            .unwrap();
        let b_spaced = text_to_vector_local(&spaced, "sans-serif", &[])
            .unwrap()
            .items[0]
            .1
            .geometry
            .tight_bounds()
            .unwrap();
        assert!(b_spaced.x1 - b_spaced.x0 > b_plain.x1 - b_plain.x0 + 16.0);

        let mut justified = sample_text("one two three four five");
        justified.width = 180.0;
        justified.align = duckx_core::TextAlign::Justify;
        let j_out = text_to_vector_local(&justified, "sans-serif", &[]).expect("justified");
        assert!(!j_out.items.is_empty());
    }

    #[test]
    fn text_outline_cache_reuses_same_generation_and_rebuilds_on_edit() {
        let mut doc = Document::new();
        let id = doc
            .add_text("Hello", sample_text("Hello"), Transform2D::IDENTITY, None)
            .expect("add text");
        let mut cache = TextOutlineCache::new();
        assert_eq!(cache.build_count(), 0);

        let first = cache
            .outlines(&doc, id, "sans-serif", &[])
            .expect("first cache entry");
        assert!(!first.glyphs.is_empty());
        assert!(!first.has_non_vector_glyphs);
        assert_eq!(cache.build_count(), 1);
        assert_eq!(cache.len(), 1);

        let second = cache
            .outlines(&doc, id, "sans-serif", &[])
            .expect("cache hit");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.build_count(), 1);

        // Edit bumps object generation -> cache misses and rebuilds.
        let Payload::Text(mut t) = doc.object_payload(id).expect("payload") else {
            panic!("expected text payload");
        };
        t.content = "World".into();
        assert!(doc.replace_payload(id, Payload::Text(t)));

        let third = cache
            .outlines(&doc, id, "sans-serif", &[])
            .expect("rebuild after edit");
        assert_eq!(cache.build_count(), 2);
        assert!(!Arc::ptr_eq(&first, &third));

        cache.retain_live(&doc);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn text_outline_cache_produces_per_glyph_aabbs_and_ignores_spaces() {
        let mut doc = Document::new();
        let mut text = sample_text("A B");
        text.font_size = 120.0;
        text.line_height = 140.0;
        text.width = 600.0;
        let id = doc
            .add_text("A B", text, Transform2D::IDENTITY, None)
            .expect("add text");
        let mut cache = TextOutlineCache::new();
        let entry = cache
            .outlines(&doc, id, "sans-serif", &[])
            .expect("outlines for A B");
        assert!(
            !entry.has_non_vector_glyphs,
            "space between A and B must not mark non-vector glyph"
        );
        assert_eq!(
            entry.glyphs.len(),
            2,
            "expected A and B as separate glyph entries"
        );
        assert!(entry.glyphs[0].bounds.max.x < entry.glyphs[1].bounds.min.x);
    }

    #[test]
    fn warm_up_and_outlines_if_ready_returns_cached_outlines() {
        crate::warm_up_text_engine(&[]);
        assert!(crate::is_text_engine_ready());

        let mut doc = Document::new();
        let id = doc
            .add_text("Hi", sample_text("Hi"), Transform2D::IDENTITY, None)
            .expect("add text");
        let mut cache = TextOutlineCache::new();
        let first = cache
            .outlines_if_ready(&doc, id, "sans-serif", &[])
            .expect("ready engine must build outlines");
        assert!(!first.glyphs.is_empty());
        assert_eq!(cache.build_count(), 1);

        let second = cache
            .outlines_if_ready(&doc, id, "sans-serif", &[])
            .expect("cached outlines");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.build_count(), 1);
    }

    #[test]
    fn includes_background_fill_and_solid_inner_border_before_glyphs() {
        let mut text = sample_text("Hi");
        text.fill = Rgba::new(0.2, 0.8, 0.5, 1.0);
        text.stroke = Rgba::new(0.0, 0.0, 0.0, 1.0);
        text.stroke_width = 6.0;
        text.corner_radius = 10.0;

        let with_bg = text_to_vector_local_with_options(&text, "sans-serif", &[], true, true)
            .expect("outline with background");
        assert_eq!(with_bg.items.len(), 2);
        assert_eq!(with_bg.items[0].0, "Text Background");
        assert_eq!(with_bg.items[1].0, "Text Outline");
        let bg = &with_bg.items[0].1;
        assert_eq!(bg.fill, Some(duckx_core::Paint::Solid(text.fill)));
        assert_eq!(bg.stroke, duckx_core::Paint::Solid(text.stroke));
        assert_eq!(bg.stroke_width, text.stroke_width);
        assert_eq!(bg.corner_radius, text.corner_radius);
        assert_eq!(bg.stroke_align, duckx_geom::StrokeAlign::Inner);

        let text_only = text_to_vector_local_with_options(&text, "sans-serif", &[], true, false)
            .expect("text only outline");
        assert_eq!(text_only.items.len(), 1);
        assert_eq!(text_only.items[0].0, "Text Outline");
    }

    #[test]
    fn background_dashed_border_uses_center_align_and_transparent_fill_is_explicit() {
        let mut text = sample_text("A");
        text.fill = Rgba::TRANSPARENT;
        text.stroke = Rgba::new(1.0, 0.0, 0.0, 1.0);
        text.stroke_width = 4.0;
        text.border_dashed = true;
        text.border_dash_length = 8.0;
        text.border_dash_gap = 5.0;

        let imported = text_to_vector_local_with_options(&text, "sans-serif", &[], true, true)
            .expect("outline with dashed border");
        assert_eq!(imported.items.len(), 2);
        let bg = &imported.items[0].1;
        assert_eq!(bg.fill, Some(duckx_core::Paint::TRANSPARENT));
        assert_eq!(bg.stroke_align, duckx_geom::StrokeAlign::Center);
        assert!(bg.border_dashed);
        assert_eq!(bg.border_dash_length, 8.0);
        assert_eq!(bg.border_dash_gap, 5.0);
    }

    #[test]
    fn empty_text_with_background_still_outputs_background_path() {
        let mut text = sample_text("   ");
        text.fill = Rgba::new(0.1, 0.4, 0.9, 1.0);

        let imported = text_to_vector_local_with_options(&text, "sans-serif", &[], true, true)
            .expect("empty text with background");
        assert_eq!(imported.items.len(), 1);
        assert_eq!(imported.items[0].0, "Text Background");
        assert_eq!(imported.items[0].1.fill, Some(duckx_core::Paint::Solid(text.fill)));

        let err = text_to_vector_local_with_options(&text, "sans-serif", &[], true, false)
            .expect_err("text only empty text must error");
        assert!(err.contains("empty"));
    }

    #[test]
    fn transparent_background_is_not_added() {
        let text = sample_text("Z");
        assert!(text_background_path(&text).is_none());
        let imported = text_to_vector_local_with_options(&text, "sans-serif", &[], true, true)
            .expect("outline transparent text");
        assert_eq!(imported.items.len(), 1);
        assert_eq!(imported.items[0].0, "Text Outline");
    }
}
