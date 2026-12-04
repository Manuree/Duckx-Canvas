//! Convert canvas [`Text`] objects into editable glyph outline [`VectorPath`]s.

use duckx_core::{Rgba, Text, TextAlign, Transform2D, Vec2, VectorPath};
use duckx_geom::{Affine, BezPath, FillRule, PathData, Point};
use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, CacheKeyFlags, Family, Metrics, Shaping, Style, Weight, Wrap,
};
use swash::zeno::Command;

use crate::rasterize::{RasterTextFont, with_text_raster_state};

/// Result of converting a text object into editable [`VectorPath`] items.
#[derive(Clone, Debug, PartialEq)]
pub struct TextVectorImport {
    pub items: Vec<(String, VectorPath, Transform2D)>,
    pub skipped: Vec<String>,
}

/// Converts a text payload into editable glyph-outline paths in the text's local box,
/// then maps them into world space with `transform` (same placement contract as SVG → Paths).
pub fn text_to_vector_in_world(
    text: &Text,
    transform: Transform2D,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<TextVectorImport, String> {
    let local = text_to_vector_local(text, default_font_family, extra_fonts)?;
    let world_affine = transform.to_affine(Vec2::new(text.width, text.height));
    Ok(map_import_to_world(local, world_affine))
}

/// Converts a text payload into editable glyph-outline paths in local box space
/// (origin at the text box top-left, y down).
pub fn text_to_vector_local(
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<TextVectorImport, String> {
    if text.content.trim().is_empty() {
        return Err("Text is empty".to_string());
    }
    let font_size = text.font_size.max(1.0);
    let line_height = text.line_height.max(1.0);
    let pad_x = text.padding.max(0.0);
    let pad_y = text.padding.max(0.0) * 0.6;
    let wrap_w = (text.width - pad_x * 2.0).max(1.0);
    let family_name = text
        .font_family
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(default_font_family);
    let runs = text.resolved_runs();
    if runs.is_empty() {
        return Err("Text has no style runs".to_string());
    }
    let align = match text.align {
        TextAlign::Left => Align::Left,
        TextAlign::Center => Align::Center,
        TextAlign::Right => Align::Right,
    };

    with_text_raster_state(extra_fonts, |font_system, swash_cache| {
        let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
        buffer.set_size(font_system, Some(wrap_w), None);
        buffer.set_wrap(font_system, Wrap::WordOrGlyph);

        let default_attrs = Attrs::new()
            .family(Family::Name(family_name))
            .weight(Weight(text.weight.round().clamp(100.0, 900.0) as u16))
            .style(if text.italic {
                Style::Italic
            } else {
                Style::Normal
            });

        let spans: Vec<(&str, Attrs<'_>)> = runs
            .iter()
            .enumerate()
            .filter_map(|(idx, run)| {
                let slice = text.content.get(run.start..run.end)?;
                let attrs = Attrs::new()
                    .family(Family::Name(family_name))
                    .weight(Weight(run.weight.round().clamp(100.0, 900.0) as u16))
                    .style(if run.italic {
                        Style::Italic
                    } else {
                        Style::Normal
                    })
                    .metadata(idx);
                Some((slice, attrs))
            })
            .collect();

        buffer.set_rich_text(
            font_system,
            spans,
            &default_attrs,
            Shaping::Advanced,
            Some(align),
        );
        buffer.shape_until_scroll(font_system, false);

        // Color buckets keep insertion order for stable undo/redo selection.
        let mut buckets: Vec<ColorBucket> = Vec::new();
        let mut skipped = Vec::new();
        let mut outlined = 0usize;
        let strike_thickness = (font_size * 0.06).max(0.75);

        for run in buffer.layout_runs() {
            let mut strike_span: Option<(usize, f32, f32, f32)> = None;

            for glyph in run.glyphs {
                let run_style = runs.get(glyph.metadata);
                let color = run_style.map(|r| r.color).unwrap_or(text.color);
                // Logical pen position (no pixel snap). cosmic-text documents this for
                // vectorial use; `physical()` integer bins were shrinking inter-glyph gaps.
                let origin_x =
                    pad_x + glyph.x + glyph.font_size * glyph.x_offset;
                let origin_y =
                    pad_y + run.line_y + glyph.y - glyph.font_size * glyph.y_offset;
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
                        let bez = commands_to_bezpath(
                            commands,
                            f64::from(origin_x),
                            f64::from(origin_y),
                        );
                        if !bez.is_empty() {
                            extend_bezpath(&mut bucket_mut(&mut buckets, color).bez, &bez);
                            outlined += 1;
                        } else {
                            push_skip_unique(
                                &mut skipped,
                                "glyph outline produced empty path",
                            );
                        }
                    }
                    _ => {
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
                            let prev_color = runs
                                .get(*meta)
                                .map(|r| r.color)
                                .unwrap_or(text.color);
                            append_strike_rect(
                                bucket_mut(&mut buckets, prev_color),
                                *min_x,
                                *max_x,
                                *y,
                                strike_thickness,
                            );
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                        None => {
                            strike_span = Some((glyph.metadata, gx0, gx1, mid_y));
                        }
                    }
                } else if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                    let prev_color = runs
                        .get(meta)
                        .map(|r| r.color)
                        .unwrap_or(text.color);
                    append_strike_rect(
                        bucket_mut(&mut buckets, prev_color),
                        min_x,
                        max_x,
                        y,
                        strike_thickness,
                    );
                }
            }

            if let Some((meta, min_x, max_x, y)) = strike_span.take() {
                let prev_color = runs
                    .get(meta)
                    .map(|r| r.color)
                    .unwrap_or(text.color);
                append_strike_rect(
                    bucket_mut(&mut buckets, prev_color),
                    min_x,
                    max_x,
                    y,
                    strike_thickness,
                );
            }
        }

        if outlined == 0 && buckets.iter().all(|b| b.bez.is_empty()) {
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
        let mut items = Vec::with_capacity(buckets.len());
        for (ordinal, bucket) in buckets.into_iter().enumerate() {
            let geom = PathData::from_bezpath(&bucket.bez, FillRule::NonZero);
            if !geom.is_valid() {
                push_skip_unique(&mut skipped, "invalid outline geometry skipped");
                continue;
            }
            let mut path = VectorPath::from_geometry(geom);
            path.fill = Some(bucket.color);
            path.stroke = Rgba::TRANSPARENT;
            path.stroke_width = 0.0;
            path.url = url.clone();
            items.push((
                format!("Text Outline {}", ordinal + 1),
                path,
                Transform2D::IDENTITY,
            ));
        }

        if items.is_empty() {
            return Err("No valid outline paths produced".to_string());
        }
        if items.len() == 1 {
            items[0].0 = "Text Outline".to_string();
        }

        Ok(TextVectorImport { items, skipped })
    })?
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

fn append_strike_rect(bucket: &mut ColorBucket, x0: f32, x1: f32, mid_y: f32, thickness: f32) {
    let left = x0.min(x1);
    let right = x0.max(x1);
    if right - left < 0.25 {
        return;
    }
    let half = thickness * 0.5;
    let top = mid_y - half;
    let bottom = mid_y + half;
    bucket.bez.move_to(Point::new(f64::from(left), f64::from(top)));
    bucket
        .bez
        .line_to(Point::new(f64::from(right), f64::from(top)));
    bucket
        .bez
        .line_to(Point::new(f64::from(right), f64::from(bottom)));
    bucket
        .bez
        .line_to(Point::new(f64::from(left), f64::from(bottom)));
    bucket.bez.close_path();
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
        assert_eq!(path.fill, Some(text.color));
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
            .filter_map(|(_, p, _)| p.fill)
            .collect();
        assert!(fills.iter().any(|c| color_eq(*c, text.color)));
        assert!(fills.iter().any(|c| color_eq(*c, Rgba::new(1.0, 0.0, 0.0, 1.0))));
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
}
