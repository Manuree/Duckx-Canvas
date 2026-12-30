//! CPU scene rasterizer and bitmap format encoder for the Rasterize tool.
//!
//! Renders selected canvas items (images, vector paths, SVGs, text boxes,
//! lines/arrows, freehand draw layers, and comic grids) back-to-front into a
//! single `tiny-skia` pixmap and encodes the result as PNG, JPEG, WebP, or BMP.

use std::collections::HashMap;
#[cfg(test)]
use std::io::Cursor;
use std::sync::Arc;

use cosmic_text::{CacheKey, CacheKeyFlags};
use duckx_core::{
    Aabb, AssetId, ComicGrid, Draw, GradientSpread, GradientStop, Line, MAX_RASTER_EDGE,
    OutputImageFormat, Paint as CorePaint, Rgba, StrokeAlign, Text, Transform2D, Vec2, VectorPath,
    inset_poly, poly_aabb, round_convex_poly,
};
use duckx_geom::Affine;
#[cfg(test)]
use image::{DynamicImage, ImageFormat, RgbaImage};
use resvg::tiny_skia::{
    BlendMode, Color as SkiaColor, FillRule, FilterQuality, GradientStop as SkiaGradientStop,
    LineCap, LineJoin, LinearGradient as SkiaLinearGradient, Mask, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point as SkiaPoint, RadialGradient as SkiaRadialGradient,
    SpreadMode as SkiaSpreadMode, Stroke, StrokeDash, Transform as SkiaTransform,
};

use crate::comic::rasterize_comic_panel_image;
use crate::decode::DecodedImage;
use crate::masked_image::BakedMaskedImage;
use crate::svg::{opt_affine, paint_box_size, parse_svg_tree};
use crate::text_engine::{
    blend_swash_glyph, build_text_buffer, fill_premul_rect_clipped, from_cosmic_color,
    premul_rgba_to_straight_rgba, rgba_to_u8, with_text_engine,
};

/// Target HiDPI scale factor for vector/text rasterization when no higher-DPI
/// image requires a denser pixel grid.
const BASE_RASTER_SCALE: f32 = 2.0;

/// Raw TTF/OTF font bytes passed into the rasterizer's font database.
pub type RasterTextFont = Vec<u8>;

/// Output bitmap format options exposed by the Rasterize menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterFormat {
    Png,
    Jpeg,
    WebP,
    Bmp,
    Tga,
    Qoi,
    Tiff,
}

impl RasterFormat {
    /// Display order for menus and pickers.
    pub const ALL: [Self; 7] = [
        Self::Png,
        Self::Jpeg,
        Self::WebP,
        Self::Bmp,
        Self::Tga,
        Self::Qoi,
        Self::Tiff,
    ];

    /// Human-readable label shown in the context submenu and status toasts.
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Tga => "TGA",
            Self::Qoi => "QOI",
            Self::Tiff => "TIFF",
        }
    }

    /// Canonical lowercase file extension without leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
            Self::Tga => "tga",
            Self::Qoi => "qoi",
            Self::Tiff => "tif",
        }
    }

    /// Context menu action identifier.
    pub fn menu_id(self) -> &'static str {
        match self {
            Self::Png => "rasterize:png",
            Self::Jpeg => "rasterize:jpg",
            Self::WebP => "rasterize:webp",
            Self::Bmp => "rasterize:bmp",
            Self::Tga => "rasterize:tga",
            Self::Qoi => "rasterize:qoi",
            Self::Tiff => "rasterize:tif",
        }
    }

    /// Parses a context menu action identifier back into a [`RasterFormat`].
    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            "rasterize:png" => Some(Self::Png),
            "rasterize:jpg" => Some(Self::Jpeg),
            "rasterize:webp" => Some(Self::WebP),
            "rasterize:bmp" => Some(Self::Bmp),
            "rasterize:tga" => Some(Self::Tga),
            "rasterize:qoi" => Some(Self::Qoi),
            "rasterize:tif" | "rasterize:tiff" => Some(Self::Tiff),
            _ => None,
        }
    }

    /// Tabler outline icon name for this format.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Png => "file-type-png",
            Self::Jpeg => "file-type-jpg",
            Self::WebP => "photo",
            Self::Bmp => "file-type-bmp",
            Self::Tga => "photo",
            Self::Qoi => "photo",
            Self::Tiff => "layers-subtract",
        }
    }

    /// Encodes straight RGBA8 pixels (`width × height × 4`) into this format.
    pub fn encode_rgba(
        self,
        width: u32,
        height: u32,
        straight_rgba: &[u8],
    ) -> Result<Vec<u8>, String> {
        let decoded = DecodedImage::new_rgba(width, height, Arc::<[u8]>::from(straight_rgba));
        let target = match self {
            Self::Png => OutputImageFormat::Png,
            Self::Jpeg => OutputImageFormat::Jpeg,
            Self::WebP => OutputImageFormat::WebP,
            Self::Bmp => OutputImageFormat::Bmp,
            Self::Tga => OutputImageFormat::Tga,
            Self::Qoi => OutputImageFormat::Qoi,
            Self::Tiff => OutputImageFormat::Tiff,
        };
        crate::image_export::encode_image(
            &decoded,
            target,
            &crate::image_export::ImageEncodeOptions::default(),
        )
        .map_err(|err| format!("Rasterize failed: {err}"))
    }
}

/// Encoded panel image bytes plus optional decode cache for Comic Grid rasterization.
#[derive(Clone, Debug)]
pub struct ComicRasterSource {
    pub bytes: Arc<[u8]>,
    pub decoded: Option<DecodedImage>,
}

/// Payload-specific snapshot for one object to rasterize.
#[derive(Clone, Debug)]
pub enum RasterItemKind {
    Image {
        width: f32,
        height: f32,
        bytes: Arc<[u8]>,
        decoded: Option<DecodedImage>,
        /// Display opacity in `0..=1`.
        opacity: f32,
    },
    Path {
        path: VectorPath,
        fallback_fill: Rgba,
    },
    Svg {
        width: f32,
        height: f32,
        bytes: Arc<[u8]>,
        color: Rgba,
        preserve_colors: bool,
    },
    Text {
        text: Text,
        default_font_family: String,
    },
    /// Pixel-exact monospace cell grid (e.g. `AsciiArtboard` wired into `TextToImage`).
    AsciiGrid {
        cells: Arc<Vec<char>>,
        grid_width: usize,
        grid_height: usize,
        cell_width: f32,
        cell_height: f32,
        font_size: f32,
        color: Rgba,
        bg_color: Rgba,
        padding: f32,
        corner_radius: f32,
    },
    Line(Line),
    /// World-space cubic connector. The item transform is ignored.
    Flow {
        points: [Vec2; 4],
        stroke: Rgba,
        stroke_width: f32,
        dashed: bool,
        dash_length: f32,
        dash_gap: f32,
        arrow_start: bool,
        arrow_end: bool,
        arrow_size_ratio: f32,
    },
    /// Numbered ring drawn after every object, on the spot a flow points at.
    FlowPin {
        at: Vec2,
        index: u32,
        color: Rgba,
    },
    Draw(Draw),
    ComicGrid {
        grid: ComicGrid,
        /// Panel source images keyed by [`AssetId`] for leaves that have images.
        sources: HashMap<AssetId, ComicRasterSource>,
    },
    /// World-space clipping group: renders `items` into an offscreen pixmap, masks by
    /// `mask_path` (world-space geometry + fill rule), and composites onto the target.
    ClipGroup {
        mask_path: duckx_core::PathData,
        items: Vec<RasterItem>,
    },
    ColorPalette {
        palette: duckx_core::ColorPalette,
        default_font_family: String,
    },
}

/// One canvas item queued for CPU rasterization, ordered back-to-front.
#[derive(Clone, Debug)]
pub struct RasterItem {
    pub transform: Transform2D,
    pub kind: RasterItemKind,
}

/// Result of [`rasterize_items`], ready to insert as a new `Payload::Image`.
#[derive(Clone, Debug)]
pub struct RasterOutput {
    pub world_bounds: Aabb,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub encoded_bytes: Vec<u8>,
}

struct DecodedSourceImage {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

enum PreparedKind {
    Image {
        width: f32,
        height: f32,
        image: DecodedSourceImage,
        opacity: f32,
    },
    Path {
        path: VectorPath,
        fallback_fill: Rgba,
    },
    Svg {
        width: f32,
        height: f32,
        bytes: Arc<[u8]>,
        color: Rgba,
        preserve_colors: bool,
    },
    Text {
        text: Text,
        default_font_family: String,
    },
    AsciiGrid {
        cells: Arc<Vec<char>>,
        grid_width: usize,
        grid_height: usize,
        cell_width: f32,
        cell_height: f32,
        font_size: f32,
        color: Rgba,
        bg_color: Rgba,
        padding: f32,
        corner_radius: f32,
    },
    Line(Line),
    Flow {
        points: [Vec2; 4],
        stroke: Rgba,
        stroke_width: f32,
        dashed: bool,
        dash_length: f32,
        dash_gap: f32,
        arrow_start: bool,
        arrow_end: bool,
        arrow_size_ratio: f32,
    },
    FlowPin {
        at: Vec2,
        index: u32,
        color: Rgba,
    },
    Draw(Draw),
    ComicGrid {
        grid: ComicGrid,
        sources: HashMap<AssetId, DecodedSourceImage>,
    },
    ClipGroup {
        mask_path: duckx_core::PathData,
        items: Vec<PreparedItem>,
    },
    Composite(Vec<PreparedItem>),
}

struct PreparedItem {
    transform: Transform2D,
    kind: PreparedKind,
    bounds: Aabb,
}

/// Composite output overrides for headless export (`--scale`, `--padding`, `--bg`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RasterCompositeOptions {
    pub scale: Option<f32>,
    pub padding: f32,
    pub background: Option<Rgba>,
}

/// Rasterizes `items` back-to-front into a single bitmap encoded as `format`.
///
/// `extra_fonts` supplies bundled application font files (TTF/OTF bytes) so
/// text objects using bundled faces (such as `Google Sans`) match the canvas.
pub fn rasterize_items(
    items: &[RasterItem],
    format: RasterFormat,
    extra_fonts: &[RasterTextFont],
) -> Result<RasterOutput, String> {
    rasterize_items_with_options(
        items,
        format,
        extra_fonts,
        &RasterCompositeOptions::default(),
    )
}

/// Rasterizes `items` back-to-front with explicit scale, world padding, and background fill.
pub fn rasterize_items_with_options(
    items: &[RasterItem],
    format: RasterFormat,
    extra_fonts: &[RasterTextFont],
    options: &RasterCompositeOptions,
) -> Result<RasterOutput, String> {
    let prepared = prepare_items(items)?;
    let raw_bounds = union_prepared_bounds(&prepared)?;
    let pad = if options.padding.is_finite() && options.padding > 0.0 {
        options.padding
    } else {
        0.0
    };
    let world_bounds = ensure_min_bounds(expand_aabb(raw_bounds, pad), 1.0);
    let (pixel_width, pixel_height) = match options.scale {
        Some(s) if s.is_finite() && s > 0.0 => duckx_core::raster_pixel_size(world_bounds, s),
        _ => automatic_pixel_size(&prepared, world_bounds),
    };
    let straight_rgba = draw_prepared_rgba_with_bg(
        &prepared,
        world_bounds,
        pixel_width,
        pixel_height,
        extra_fonts,
        options.background,
    )?;
    let encoded_bytes = format.encode_rgba(pixel_width, pixel_height, &straight_rgba)?;
    Ok(RasterOutput {
        world_bounds,
        pixel_width,
        pixel_height,
        encoded_bytes,
    })
}

/// Draws `items` into an exact pixel size mapped from `world_bounds`.
///
/// The menu rasterizer computes its automatic density, then uses this same draw.
/// Straight RGBA matches the other image nodes.
pub fn rasterize_items_exact(
    items: &[RasterItem],
    world_bounds: Aabb,
    pixel_width: u32,
    pixel_height: u32,
    extra_fonts: &[RasterTextFont],
) -> Result<DecodedImage, String> {
    if pixel_width == 0 || pixel_height == 0 {
        return Err("Rasterize failed: empty output image".to_string());
    }
    let prepared = prepare_items(items)?;
    let straight_rgba = draw_prepared_rgba(
        &prepared,
        world_bounds,
        pixel_width,
        pixel_height,
        extra_fonts,
    )?;
    Ok(DecodedImage::new_rgba(
        pixel_width,
        pixel_height,
        Arc::from(straight_rgba),
    ))
}

fn prepare_items(items: &[RasterItem]) -> Result<Vec<PreparedItem>, String> {
    if items.is_empty() {
        return Err("Rasterize failed: no supported objects selected".to_string());
    }
    let mut prepared = Vec::with_capacity(items.len());
    for item in items {
        let (kind, bounds) = prepare_item(item)?;
        prepared.push(PreparedItem {
            transform: item.transform,
            kind,
            bounds,
        });
    }
    Ok(prepared)
}

fn union_prepared_bounds(prepared: &[PreparedItem]) -> Result<Aabb, String> {
    let mut union_bounds: Option<Aabb> = None;
    for item in prepared {
        union_bounds = Some(match union_bounds {
            Some(acc) => union_aabb(acc, item.bounds),
            None => item.bounds,
        });
    }
    let world_bounds = union_bounds.ok_or_else(|| "Rasterize failed: empty bounds".to_string())?;
    Ok(ensure_min_bounds(world_bounds, 1.0))
}

fn max_item_density(prepared: &[PreparedItem], mut target_scale: f32) -> f32 {
    for item in prepared {
        match &item.kind {
            PreparedKind::Image {
                width,
                height,
                image,
                ..
            } => {
                let world_w = (width * item.transform.scale.x).abs().max(1e-3);
                let world_h = (height * item.transform.scale.y).abs().max(1e-3);
                let native_density =
                    (image.width as f32 / world_w).max(image.height as f32 / world_h);
                if native_density.is_finite() {
                    target_scale = target_scale.max(native_density);
                }
            }
            PreparedKind::ComicGrid { grid, sources } if !sources.is_empty() => {
                let eval = grid.evaluate();
                let half_stroke = (grid.border_width * 0.5).max(0.0);
                for leaf in &eval.leaves {
                    let Some(asset) = leaf.image_asset else {
                        continue;
                    };
                    let Some(image) = sources.get(&asset) else {
                        continue;
                    };
                    let inset = inset_poly(&leaf.polygon, half_stroke);
                    let poly: &[(f32, f32)] = if inset.len() >= 3 {
                        &inset
                    } else {
                        &leaf.polygon
                    };
                    if poly.len() < 3 {
                        continue;
                    }
                    let poly_owned = poly.to_vec();
                    let (xmin, ymin, xmax, ymax) = poly_aabb(&poly_owned);
                    let panel_w = ((xmax - xmin) * item.transform.scale.x.abs()).max(1e-3);
                    let panel_h = ((ymax - ymin) * item.transform.scale.y.abs()).max(1e-3);
                    let native_density =
                        (image.width as f32 / panel_w).max(image.height as f32 / panel_h);
                    if native_density.is_finite() {
                        target_scale = target_scale.max(native_density);
                    }
                }
            }
            PreparedKind::ClipGroup { items, .. } | PreparedKind::Composite(items) => {
                target_scale = max_item_density(items, target_scale);
            }
            _ => {}
        }
    }
    target_scale
}

fn automatic_pixel_size(prepared: &[PreparedItem], world_bounds: Aabb) -> (u32, u32) {
    let target_scale = max_item_density(prepared, BASE_RASTER_SCALE);

    let longest = world_bounds.width().max(world_bounds.height()).max(1.0);
    let scale = target_scale.min(MAX_RASTER_EDGE as f32 / longest).max(1e-3);
    let pixel_width = (world_bounds.width() * scale)
        .round()
        .clamp(1.0, MAX_RASTER_EDGE as f32) as u32;
    let pixel_height = (world_bounds.height() * scale)
        .round()
        .clamp(1.0, MAX_RASTER_EDGE as f32) as u32;
    (pixel_width, pixel_height)
}

#[allow(dead_code)]
fn draw_prepared_rgba(
    prepared: &[PreparedItem],
    world_bounds: Aabb,
    pixel_width: u32,
    pixel_height: u32,
    extra_fonts: &[RasterTextFont],
) -> Result<Vec<u8>, String> {
    draw_prepared_rgba_with_bg(
        prepared,
        world_bounds,
        pixel_width,
        pixel_height,
        extra_fonts,
        None,
    )
}

fn draw_prepared_rgba_with_bg(
    prepared: &[PreparedItem],
    world_bounds: Aabb,
    pixel_width: u32,
    pixel_height: u32,
    extra_fonts: &[RasterTextFont],
    background: Option<Rgba>,
) -> Result<Vec<u8>, String> {
    let sx = pixel_width as f32 / world_bounds.width().max(1e-3);
    let sy = pixel_height as f32 / world_bounds.height().max(1e-3);
    let stroke_scale = 0.5 * (sx + sy);
    let mut pixmap = Pixmap::new(pixel_width, pixel_height)
        .ok_or_else(|| "Rasterize failed: could not allocate output image".to_string())?;
    if let Some(bg) = background
        && bg.a > 0.0
    {
        pixmap.fill(skia_color(bg));
    }
    let ctx = RasterSpace {
        world_bounds,
        sx,
        sy,
        stroke_scale,
    };
    draw_prepared_items(&mut pixmap, ctx, prepared, extra_fonts)?;
    Ok(premul_rgba_to_straight_rgba(pixmap.data()))
}

/// Rasterizes `items` back-to-front clipped to the intersection of every world-space
/// mask path in `mask_paths`, returning straight RGBA pixels and the world AABB covered.
/// Returns `Ok(None)` when content and masks do not intersect or produce no visible pixels.
pub fn rasterize_items_masked_rgba(
    items: &[RasterItem],
    mask_paths: &[duckx_core::PathData],
    target_scale: f32,
    max_dim: f32,
    extra_fonts: &[RasterTextFont],
) -> Result<Option<BakedMaskedImage>, String> {
    if items.is_empty() || mask_paths.is_empty() {
        return Ok(None);
    }

    let mut mask_world_bounds: Option<Aabb> = None;
    for mask_path in mask_paths {
        let Some(rect) = mask_path
            .tight_bounds()
            .or_else(|| mask_path.control_bounds())
        else {
            return Ok(None);
        };
        let aabb = Aabb {
            min: Vec2::new(rect.x0 as f32, rect.y0 as f32),
            max: Vec2::new(rect.x1 as f32, rect.y1 as f32),
        };
        mask_world_bounds = Some(match mask_world_bounds {
            Some(prev) => intersect_aabb(prev, aabb),
            None => aabb,
        });
    }
    let Some(mask_world_bounds) = mask_world_bounds else {
        return Ok(None);
    };
    if mask_world_bounds.max.x <= mask_world_bounds.min.x
        || mask_world_bounds.max.y <= mask_world_bounds.min.y
    {
        return Ok(None);
    }

    let mut prepared = Vec::with_capacity(items.len());
    let mut content_world_bounds: Option<Aabb> = None;
    for item in items {
        let (kind, bounds) = prepare_item(item)?;
        content_world_bounds = Some(match content_world_bounds {
            Some(acc) => union_aabb(acc, bounds),
            None => bounds,
        });
        prepared.push(PreparedItem {
            transform: item.transform,
            kind,
            bounds,
        });
    }
    let Some(content_world_bounds) = content_world_bounds else {
        return Ok(None);
    };

    let mut visible_bounds = intersect_aabb(content_world_bounds, mask_world_bounds);
    if visible_bounds.max.x <= visible_bounds.min.x || visible_bounds.max.y <= visible_bounds.min.y
    {
        return Ok(None);
    }

    let pad = (1.0 / target_scale.max(0.25)).min(2.0);
    visible_bounds = expand_aabb(visible_bounds, pad);

    let cap = max_dim.clamp(64.0, MAX_RASTER_EDGE as f32);
    let longest = visible_bounds.width().max(visible_bounds.height()).max(1.0);
    let scale = target_scale.max(0.25).min(cap / longest).max(1e-3);
    let pixel_width = (visible_bounds.width() * scale).round().clamp(1.0, cap) as u32;
    let pixel_height = (visible_bounds.height() * scale).round().clamp(1.0, cap) as u32;

    let sx = pixel_width as f32 / visible_bounds.width().max(1e-3);
    let sy = pixel_height as f32 / visible_bounds.height().max(1e-3);
    let stroke_scale = 0.5 * (sx + sy);

    let mut pixmap = Pixmap::new(pixel_width, pixel_height)
        .ok_or_else(|| "Rasterize failed: could not allocate masked output image".to_string())?;

    let ctx = RasterSpace {
        world_bounds: visible_bounds,
        sx,
        sy,
        stroke_scale,
    };

    draw_prepared_items(&mut pixmap, ctx, &prepared, extra_fonts)?;

    for mask_path in mask_paths {
        let Some(skia_path) =
            build_skia_geometry(ctx, Transform2D::IDENTITY, mask_path, Vec2::ZERO)
        else {
            return Ok(None);
        };
        let Some(mut mask) = Mask::new(pixel_width, pixel_height) else {
            return Err("Rasterize failed: could not allocate clip mask".to_string());
        };
        let fill_rule = match mask_path.fill_rule {
            duckx_core::FillRule::EvenOdd => FillRule::EvenOdd,
            duckx_core::FillRule::NonZero => FillRule::Winding,
        };
        mask.fill_path(&skia_path, fill_rule, true, SkiaTransform::identity());
        let cov_data = mask.data();
        for (px, &cov) in pixmap.data_mut().chunks_exact_mut(4).zip(cov_data.iter()) {
            if cov == 0 {
                px.copy_from_slice(&[0, 0, 0, 0]);
            } else if cov < 255 {
                let c = cov as u16;
                px[0] = ((px[0] as u16 * c + 127) / 255) as u8;
                px[1] = ((px[1] as u16 * c + 127) / 255) as u8;
                px[2] = ((px[2] as u16 * c + 127) / 255) as u8;
                px[3] = ((px[3] as u16 * c + 127) / 255) as u8;
            }
        }
    }

    if pixmap.data().chunks_exact(4).all(|px| px[3] == 0) {
        return Ok(None);
    }

    let straight_rgba = premul_rgba_to_straight_rgba(pixmap.data());
    Ok(Some(BakedMaskedImage {
        width: pixel_width,
        height: pixel_height,
        rgba: straight_rgba,
        aabb: (
            visible_bounds.min.x,
            visible_bounds.min.y,
            visible_bounds.max.x,
            visible_bounds.max.y,
        ),
    }))
}

fn intersect_aabb(a: Aabb, b: Aabb) -> Aabb {
    Aabb {
        min: Vec2::new(a.min.x.max(b.min.x), a.min.y.max(b.min.y)),
        max: Vec2::new(a.max.x.min(b.max.x), a.max.y.min(b.max.y)),
    }
}

fn draw_prepared_items(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    prepared: &[PreparedItem],
    extra_fonts: &[RasterTextFont],
) -> Result<(), String> {
    for item in prepared {
        match &item.kind {
            PreparedKind::Image {
                width,
                height,
                image,
                opacity,
            } => {
                draw_image(
                    pixmap,
                    ctx,
                    item.transform,
                    *width,
                    *height,
                    image,
                    *opacity,
                )?;
            }
            PreparedKind::Path {
                path,
                fallback_fill,
            } => {
                draw_path(pixmap, ctx, item.transform, path, *fallback_fill);
            }
            PreparedKind::Svg {
                width,
                height,
                bytes,
                color,
                preserve_colors,
            } => {
                draw_svg(
                    pixmap,
                    ctx,
                    item.transform,
                    *width,
                    *height,
                    bytes,
                    *color,
                    *preserve_colors,
                    item.bounds,
                )?;
            }
            PreparedKind::Text {
                text,
                default_font_family,
            } => {
                draw_text(
                    pixmap,
                    ctx,
                    item.transform,
                    text,
                    default_font_family,
                    extra_fonts,
                )?;
            }
            PreparedKind::AsciiGrid {
                cells,
                grid_width,
                grid_height,
                cell_width,
                cell_height,
                font_size,
                color,
                bg_color,
                padding,
                corner_radius,
            } => {
                draw_ascii_grid(
                    pixmap,
                    ctx,
                    cells,
                    *grid_width,
                    *grid_height,
                    *cell_width,
                    *cell_height,
                    *font_size,
                    *color,
                    *bg_color,
                    *padding,
                    *corner_radius,
                    extra_fonts,
                )?;
            }
            PreparedKind::Line(line) => {
                draw_line(pixmap, ctx, item.transform, line);
            }
            PreparedKind::Flow {
                points,
                stroke,
                stroke_width,
                dashed,
                dash_length,
                dash_gap,
                arrow_start,
                arrow_end,
                arrow_size_ratio,
            } => {
                draw_flow(
                    pixmap,
                    ctx,
                    points,
                    *stroke,
                    *stroke_width,
                    *dashed,
                    *dash_length,
                    *dash_gap,
                    *arrow_start,
                    *arrow_end,
                    *arrow_size_ratio,
                );
            }
            PreparedKind::FlowPin { at, index, color } => {
                draw_flow_pin(pixmap, ctx, *at, *index, *color);
            }
            PreparedKind::Draw(draw) => {
                draw_ink(pixmap, ctx, item.transform, draw);
            }
            PreparedKind::ComicGrid { grid, sources } => {
                draw_comic_grid(pixmap, ctx, item.transform, grid, sources)?;
            }
            PreparedKind::ClipGroup { mask_path, items } => {
                draw_clip_group(pixmap, ctx, mask_path, items, extra_fonts)?;
            }
            PreparedKind::Composite(items) => {
                draw_prepared_items(pixmap, ctx, items, extra_fonts)?;
            }
        }
    }
    Ok(())
}

fn draw_clip_group(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    mask_path: &duckx_core::PathData,
    items: &[PreparedItem],
    extra_fonts: &[RasterTextFont],
) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let Some(rect) = mask_path.tight_bounds().or_else(|| mask_path.control_bounds()) else {
        return Ok(());
    };
    let (px0_f, py0_f) = ctx.world_to_pixel(Vec2::new(rect.x0 as f32, rect.y0 as f32));
    let (px1_f, py1_f) = ctx.world_to_pixel(Vec2::new(rect.x1 as f32, rect.y1 as f32));
    let pad = 2.0f32;
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = (px0_f.min(px1_f) - pad).floor().clamp(0.0, pw as f32) as i32;
    let y0 = (py0_f.min(py1_f) - pad).floor().clamp(0.0, ph as f32) as i32;
    let x1 = (px0_f.max(px1_f) + pad).ceil().clamp(0.0, pw as f32) as i32;
    let y1 = (py0_f.max(py1_f) + pad).ceil().clamp(0.0, ph as f32) as i32;
    if x1 <= x0 || y1 <= y0 {
        return Ok(());
    }
    let sub_w = (x1 - x0) as u32;
    let sub_h = (y1 - y0) as u32;
    let Some(mut sub_pixmap) = Pixmap::new(sub_w, sub_h) else {
        return Err("Rasterize failed: could not allocate clip group layer".to_string());
    };
    let inv_sx = if ctx.sx.abs() > 1e-6 { 1.0 / ctx.sx } else { 0.0 };
    let inv_sy = if ctx.sy.abs() > 1e-6 { 1.0 / ctx.sy } else { 0.0 };
    let sub_world_min = Vec2::new(
        ctx.world_bounds.min.x + x0 as f32 * inv_sx,
        ctx.world_bounds.min.y + y0 as f32 * inv_sy,
    );
    let sub_world_max = Vec2::new(
        ctx.world_bounds.min.x + x1 as f32 * inv_sx,
        ctx.world_bounds.min.y + y1 as f32 * inv_sy,
    );
    let sub_ctx = RasterSpace {
        world_bounds: Aabb {
            min: sub_world_min,
            max: sub_world_max,
        },
        sx: ctx.sx,
        sy: ctx.sy,
        stroke_scale: ctx.stroke_scale,
    };

    draw_prepared_items(&mut sub_pixmap, sub_ctx, items, extra_fonts)?;

    let Some(skia_mask_path) =
        build_skia_geometry(sub_ctx, Transform2D::IDENTITY, mask_path, Vec2::ZERO)
    else {
        return Ok(());
    };
    let Some(mut mask) = Mask::new(sub_w, sub_h) else {
        return Err("Rasterize failed: could not allocate clip group mask".to_string());
    };
    let fill_rule = match mask_path.fill_rule {
        duckx_core::FillRule::EvenOdd => FillRule::EvenOdd,
        duckx_core::FillRule::NonZero => FillRule::Winding,
    };
    mask.fill_path(&skia_mask_path, fill_rule, true, SkiaTransform::identity());
    for (px, &cov) in sub_pixmap
        .data_mut()
        .chunks_exact_mut(4)
        .zip(mask.data().iter())
    {
        if cov == 0 {
            px.copy_from_slice(&[0, 0, 0, 0]);
        } else if cov < 255 {
            let c = cov as u16;
            px[0] = ((px[0] as u16 * c + 127) / 255) as u8;
            px[1] = ((px[1] as u16 * c + 127) / 255) as u8;
            px[2] = ((px[2] as u16 * c + 127) / 255) as u8;
            px[3] = ((px[3] as u16 * c + 127) / 255) as u8;
        }
    }

    pixmap.draw_pixmap(
        x0,
        y0,
        sub_pixmap.as_ref(),
        &PixmapPaint::default(),
        SkiaTransform::identity(),
        None,
    );
    Ok(())
}

#[derive(Clone, Copy)]
struct RasterSpace {
    world_bounds: Aabb,
    sx: f32,
    sy: f32,
    stroke_scale: f32,
}

impl RasterSpace {
    fn world_to_pixel(self, world: Vec2) -> (f32, f32) {
        (
            (world.x - self.world_bounds.min.x) * self.sx,
            (world.y - self.world_bounds.min.y) * self.sy,
        )
    }

    fn world_to_pixel_transform(self) -> SkiaTransform {
        SkiaTransform::from_translate(-self.world_bounds.min.x, -self.world_bounds.min.y)
            .post_scale(self.sx, self.sy)
    }
}

fn prepare_item(item: &RasterItem) -> Result<(PreparedKind, Aabb), String> {
    let transform = item.transform;
    match &item.kind {
        RasterItemKind::Image {
            width,
            height,
            bytes,
            decoded,
            opacity,
        } => {
            let image = if let Some(cached) = decoded {
                DecodedSourceImage {
                    width: cached.width,
                    height: cached.height,
                    rgba: Arc::clone(&cached.rgba),
                }
            } else {
                let dyn_img = image::load_from_memory(bytes)
                    .map_err(|_| "Rasterize failed: image could not be opened".to_string())?;
                let rgba = dyn_img.to_rgba8();
                DecodedSourceImage {
                    width: rgba.width(),
                    height: rgba.height(),
                    rgba: Arc::from(rgba.into_raw()),
                }
            };
            let bounds = abs_box_world_aabb(transform, Vec2::new(*width, *height));
            let opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            Ok((
                PreparedKind::Image {
                    width: *width,
                    height: *height,
                    image,
                    opacity,
                },
                bounds,
            ))
        }
        RasterItemKind::Path {
            path,
            fallback_fill,
        } => {
            let bounds = path_visual_bounds(transform, path);
            Ok((
                PreparedKind::Path {
                    path: path.clone(),
                    fallback_fill: *fallback_fill,
                },
                bounds,
            ))
        }
        RasterItemKind::Svg {
            width,
            height,
            bytes,
            color,
            preserve_colors,
        } => {
            let bounds = abs_box_world_aabb(transform, Vec2::new(*width, *height));
            Ok((
                PreparedKind::Svg {
                    width: *width,
                    height: *height,
                    bytes: Arc::clone(bytes),
                    color: *color,
                    preserve_colors: *preserve_colors,
                },
                bounds,
            ))
        }
        RasterItemKind::Text {
            text,
            default_font_family,
        } => {
            let bounds = text_visual_bounds(transform, text);
            Ok((
                PreparedKind::Text {
                    text: text.clone(),
                    default_font_family: default_font_family.clone(),
                },
                bounds,
            ))
        }
        RasterItemKind::AsciiGrid {
            cells,
            grid_width,
            grid_height,
            cell_width,
            cell_height,
            font_size,
            color,
            bg_color,
            padding,
            corner_radius,
        } => {
            let lw = (*grid_width).max(1) as f32 * (*cell_width).max(1.0) + (*padding).max(0.0) * 2.0;
            let lh = (*grid_height).max(1) as f32 * (*cell_height).max(1.0) + (*padding).max(0.0) * 2.0;
            let bounds = Aabb {
                min: transform.translation,
                max: Vec2::new(transform.translation.x + lw, transform.translation.y + lh),
            };
            Ok((
                PreparedKind::AsciiGrid {
                    cells: Arc::clone(cells),
                    grid_width: *grid_width,
                    grid_height: *grid_height,
                    cell_width: *cell_width,
                    cell_height: *cell_height,
                    font_size: *font_size,
                    color: *color,
                    bg_color: *bg_color,
                    padding: *padding,
                    corner_radius: *corner_radius,
                },
                bounds,
            ))
        }
        RasterItemKind::Line(line) => {
            let bounds = line_visual_bounds(transform, line);
            Ok((PreparedKind::Line(line.clone()), bounds))
        }
        RasterItemKind::Flow {
            points,
            stroke,
            stroke_width,
            dashed,
            dash_length,
            dash_gap,
            arrow_start,
            arrow_end,
            arrow_size_ratio,
        } => {
            let mut min = points[0];
            let mut max = points[0];
            for point in points {
                min.x = min.x.min(point.x);
                min.y = min.y.min(point.y);
                max.x = max.x.max(point.x);
                max.y = max.y.max(point.y);
            }
            let pad = stroke_width * (1.0 + arrow_size_ratio);
            Ok((
                PreparedKind::Flow {
                    points: *points,
                    stroke: *stroke,
                    stroke_width: *stroke_width,
                    dashed: *dashed,
                    dash_length: *dash_length,
                    dash_gap: *dash_gap,
                    arrow_start: *arrow_start,
                    arrow_end: *arrow_end,
                    arrow_size_ratio: *arrow_size_ratio,
                },
                Aabb {
                    min: Vec2::new(min.x - pad, min.y - pad),
                    max: Vec2::new(max.x + pad, max.y + pad),
                },
            ))
        }
        RasterItemKind::FlowPin { at, index, color } => Ok((
            PreparedKind::FlowPin {
                at: *at,
                index: *index,
                color: *color,
            },
            Aabb {
                min: Vec2::new(at.x - 8.0, at.y - 8.0),
                max: Vec2::new(at.x + 8.0, at.y + 8.0),
            },
        )),
        RasterItemKind::Draw(draw) => {
            let bounds = draw_visual_bounds(transform, draw);
            Ok((PreparedKind::Draw(draw.clone()), bounds))
        }
        RasterItemKind::ComicGrid { grid, sources } => {
            let mut decoded_sources = HashMap::with_capacity(sources.len());
            for (asset, source) in sources {
                let image = if let Some(cached) = &source.decoded {
                    DecodedSourceImage {
                        width: cached.width,
                        height: cached.height,
                        rgba: Arc::clone(&cached.rgba),
                    }
                } else {
                    let dyn_img = image::load_from_memory(&source.bytes).map_err(|_| {
                        "Rasterize failed: comic panel image could not be opened".to_string()
                    })?;
                    let rgba = dyn_img.to_rgba8();
                    DecodedSourceImage {
                        width: rgba.width(),
                        height: rgba.height(),
                        rgba: Arc::from(rgba.into_raw()),
                    }
                };
                decoded_sources.insert(*asset, image);
            }
            let bounds = abs_box_world_aabb(transform, grid.size());
            Ok((
                PreparedKind::ComicGrid {
                    grid: grid.clone(),
                    sources: decoded_sources,
                },
                bounds,
            ))
        }
        RasterItemKind::ClipGroup { mask_path, items } => {
            let mut prepared_children = Vec::with_capacity(items.len());
            let mut children_bounds: Option<Aabb> = None;
            for child in items {
                let (kind, b) = prepare_item(child)?;
                children_bounds = Some(match children_bounds {
                    Some(acc) => union_aabb(acc, b),
                    None => b,
                });
                prepared_children.push(PreparedItem {
                    transform: child.transform,
                    kind,
                    bounds: b,
                });
            }
            let mask_bounds = mask_path
                .tight_bounds()
                .or_else(|| mask_path.control_bounds())
                .map(|r| Aabb {
                    min: Vec2::new(r.x0 as f32, r.y0 as f32),
                    max: Vec2::new(r.x1 as f32, r.y1 as f32),
                })
                .unwrap_or(Aabb {
                    min: Vec2::ZERO,
                    max: Vec2::ZERO,
                });
            let visible_bounds = match children_bounds {
                Some(cb) => {
                    let inter = intersect_aabb(cb, mask_bounds);
                    if inter.max.x > inter.min.x && inter.max.y > inter.min.y {
                        inter
                    } else {
                        mask_bounds
                    }
                }
                None => mask_bounds,
            };
            Ok((
                PreparedKind::ClipGroup {
                    mask_path: mask_path.clone(),
                    items: prepared_children,
                },
                visible_bounds,
            ))
        }
        RasterItemKind::ColorPalette {
            palette,
            default_font_family,
        } => {
            let mut sub_items = Vec::with_capacity(2 + palette.swatches.len() * 2);
            let mut bg = VectorPath::rectangle(
                palette.width,
                palette.height,
                palette.corner_radius,
            );
            bg.fill = Some(duckx_core::Paint::solid(Rgba::new(0.98, 0.98, 0.99, 1.0)));
            bg.stroke = duckx_core::Paint::solid(Rgba::new(0.0, 0.0, 0.0, 0.12));
            bg.stroke_width = 1.0;
            sub_items.push(RasterItem {
                transform: item.transform,
                kind: RasterItemKind::Path {
                    path: bg,
                    fallback_fill: Rgba::new(0.98, 0.98, 0.99, 1.0),
                },
            });

            let (tx, ty, tw, th) = palette.title_rect();
            let mut title = Text::new(palette.title.as_ref());
            title.width = tw;
            title.height = th;
            title.font_size = palette.title_font_size;
            title.line_height = palette.title_font_size * 1.25;
            title.padding = 0.0;
            title.color = Rgba::new(0.18, 0.20, 0.24, 1.0);
            let base_pos = item.transform.translation;
            let one = Vec2::new(1.0, 1.0);
            sub_items.push(RasterItem {
                transform: Transform2D {
                    translation: Vec2::new(base_pos.x + tx, base_pos.y + ty),
                    rotation: 0.0,
                    scale: one,
                },
                kind: RasterItemKind::Text {
                    text: title,
                    default_font_family: default_font_family.clone(),
                },
            });

            for (i, swatch) in palette.swatches.iter().enumerate() {
                if let Some((sx, sy, sw, sh)) = palette.swatch_rect(i) {
                    let mut rect = VectorPath::rectangle(sw, sh, palette.swatch_corner_radius);
                    rect.fill = Some(duckx_core::Paint::solid(swatch.color));
                    rect.stroke_width = 0.0;
                    sub_items.push(RasterItem {
                        transform: Transform2D {
                            translation: Vec2::new(base_pos.x + sx, base_pos.y + sy),
                            rotation: 0.0,
                            scale: one,
                        },
                        kind: RasterItemKind::Path {
                            path: rect,
                            fallback_fill: swatch.color,
                        },
                    });

                    let mut label = Text::new(swatch.name.as_ref());
                    label.width = (sw - 8.0).max(16.0);
                    label.height = palette.label_font_size * 1.4;
                    label.font_size = palette.label_font_size;
                    label.line_height = palette.label_font_size * 1.25;
                    label.padding = 0.0;
                    label.color = swatch.contrasting_text_color();
                    sub_items.push(RasterItem {
                        transform: Transform2D {
                            translation: Vec2::new(
                                base_pos.x + sx + 4.0,
                                base_pos.y + sy + sh - palette.label_font_size - 6.0,
                            ),
                            rotation: 0.0,
                            scale: one,
                        },
                        kind: RasterItemKind::Text {
                            text: label,
                            default_font_family: default_font_family.clone(),
                        },
                    });
                }
            }

            let mut prepared_children = Vec::with_capacity(sub_items.len());
            let mut acc_bounds: Option<Aabb> = None;
            for child in sub_items {
                let child_transform = child.transform;
                let (kind, b) = prepare_item(&child)?;
                acc_bounds = Some(match acc_bounds {
                    Some(acc) => union_aabb(acc, b),
                    None => b,
                });
                prepared_children.push(PreparedItem {
                    transform: child_transform,
                    kind,
                    bounds: b,
                });
            }
            let bounds = acc_bounds.unwrap_or(Aabb {
                min: base_pos,
                max: Vec2::new(base_pos.x + palette.width, base_pos.y + palette.height),
            });
            Ok((PreparedKind::Composite(prepared_children), bounds))
        }
    }
}

/// Computes the world AABB of an axis-aligned/rotated box whose screen size uses
/// `abs(scale)` centered on `translation + local * 0.5`, matching `project::place_box`.
fn abs_box_world_aabb(transform: Transform2D, local: Vec2) -> Aabb {
    let abs_scale = Vec2::new(transform.scale.x.abs(), transform.scale.y.abs());
    let abs_transform = Transform2D {
        translation: transform.translation,
        rotation: transform.rotation,
        scale: abs_scale,
    };
    abs_transform.world_aabb(local)
}

/// Rasterizes a single [`VectorPath`] (fill + stroke, including gradients) over `world_bounds`
/// into straight BGRA bytes (`pixel_width × pixel_height × 4`) with transparent-border RGB
/// bleeding suitable for GPU texture upload.
pub fn rasterize_path_bgra(
    path: &VectorPath,
    transform: Transform2D,
    fallback_fill: Rgba,
    world_bounds: Aabb,
    pixel_width: u32,
    pixel_height: u32,
) -> Option<Vec<u8>> {
    if pixel_width == 0
        || pixel_height == 0
        || pixel_width > MAX_RASTER_EDGE
        || pixel_height > MAX_RASTER_EDGE
    {
        return None;
    }
    let wb_w = world_bounds.width();
    let wb_h = world_bounds.height();
    if !wb_w.is_finite() || !wb_h.is_finite() || wb_w <= 1e-4 || wb_h <= 1e-4 {
        return None;
    }
    let sx = pixel_width as f32 / wb_w;
    let sy = pixel_height as f32 / wb_h;
    let stroke_scale = 0.5 * (sx + sy);
    let mut pixmap = Pixmap::new(pixel_width, pixel_height)?;
    let ctx = RasterSpace {
        world_bounds,
        sx,
        sy,
        stroke_scale,
    };
    draw_path(&mut pixmap, ctx, transform, path, fallback_fill);
    let premul = pixmap.data();
    let mut bgra = Vec::with_capacity(premul.len());
    for px in premul.chunks_exact(4) {
        let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
        if a == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            bgra.extend_from_slice(&[b, g, r, 255]);
        } else {
            let a16 = a as u16;
            let half = a16 / 2;
            let ur = (((r as u16 * 255) + half) / a16).min(255) as u8;
            let ug = (((g as u16 * 255) + half) / a16).min(255) as u8;
            let ub = (((b as u16 * 255) + half) / a16).min(255) as u8;
            bgra.extend_from_slice(&[ub, ug, ur, a]);
        }
    }
    crate::alpha::bleed_bgra_transparent_rgb(pixel_width, pixel_height, &mut bgra);
    Some(bgra)
}

pub fn path_visual_bounds(transform: Transform2D, path: &VectorPath) -> Aabb {
    let size = path.size();
    let resolved = path.resolved_geometry(transform.scale);
    let mut aabb = Aabb::from_points(
        resolved
            .subpaths
            .iter()
            .flat_map(|sp| sp.points.iter())
            .flat_map(|pt| pt.samples())
            .map(|local| transform.map_point(Vec2::new(local.x as f32, local.y as f32), size)),
    )
    .unwrap_or_else(|| transform.world_aabb(size));
    aabb = union_aabb(aabb, transform.world_aabb(size));
    if path.stroke_width > 0.0 && path.stroke.is_visible() {
        aabb = expand_aabb(aabb, path.stroke_outward_pad() + 1.0);
        if path.stroke_align == StrokeAlign::Outer
            && let Some(stroke_geom) = path.resolved_stroke_geometry(transform.scale)
            && stroke_geom.is_valid()
        {
            use duckx_geom::Shape as _;
            let mut bez = stroke_geom.to_bezpath();
            bez.apply_affine(transform.to_affine(size));
            let r = bez.bounding_box();
            aabb = union_aabb(
                aabb,
                Aabb {
                    min: Vec2::new(r.x0 as f32 - 1.0, r.y0 as f32 - 1.0),
                    max: Vec2::new(r.x1 as f32 + 1.0, r.y1 as f32 + 1.0),
                },
            );
        }
    }
    aabb
}

fn text_visual_bounds(transform: Transform2D, text: &Text) -> Aabb {
    let mut aabb = abs_box_world_aabb(transform, Vec2::new(text.width, text.height));
    if text.border_dashed && text.stroke_width > 0.0 && text.stroke.a > 0.001 {
        aabb = expand_aabb(aabb, text.stroke_width * 0.5 + 1.0);
    }
    aabb
}

fn line_visual_bounds(transform: Transform2D, line: &Line) -> Aabb {
    let (w_start, w_end) = line.world_endpoints(transform);
    let mut aabb = Aabb::from_points([w_start, w_end]).unwrap_or(Aabb {
        min: w_start,
        max: w_start,
    });
    if line.stroke_width > 0.0 && line.stroke.a > 0.001 {
        aabb = expand_aabb(aabb, line.stroke_width * 0.5 + 1.0);
        if let Some((ux, uy, half_len, half_w)) = line_arrow_geometry_world(w_start, w_end, line) {
            if line.arrow_start {
                for pt in arrow_triangle_world(w_start, -ux, -uy, half_len, half_w) {
                    aabb = union_point(aabb, pt);
                }
            }
            if line.arrow_end {
                for pt in arrow_triangle_world(w_end, ux, uy, half_len, half_w) {
                    aabb = union_point(aabb, pt);
                }
            }
        }
    }
    aabb
}

fn draw_visual_bounds(transform: Transform2D, draw: &Draw) -> Aabb {
    let mut acc: Option<Aabb> = None;
    for stroke in &draw.strokes {
        let stroke_aabb = Aabb::from_points(
            stroke
                .points
                .iter()
                .map(|&pt| transform.map_point(pt, draw.size)),
        );
        if let Some(aabb) = stroke_aabb {
            let expanded = expand_aabb(aabb, stroke.width.max(0.0) * 0.5 + 1.0);
            acc = Some(match acc {
                Some(prev) => union_aabb(prev, expanded),
                None => expanded,
            });
        }
    }
    acc.unwrap_or_else(|| transform.world_aabb(draw.size))
}

fn union_aabb(a: Aabb, b: Aabb) -> Aabb {
    Aabb {
        min: Vec2::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
        max: Vec2::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
    }
}

fn union_point(a: Aabb, p: Vec2) -> Aabb {
    Aabb {
        min: Vec2::new(a.min.x.min(p.x), a.min.y.min(p.y)),
        max: Vec2::new(a.max.x.max(p.x), a.max.y.max(p.y)),
    }
}

fn expand_aabb(a: Aabb, pad: f32) -> Aabb {
    let pad = if pad.is_finite() { pad.max(0.0) } else { 0.0 };
    Aabb {
        min: Vec2::new(a.min.x - pad, a.min.y - pad),
        max: Vec2::new(a.max.x + pad, a.max.y + pad),
    }
}

fn ensure_min_bounds(mut aabb: Aabb, min_extent: f32) -> Aabb {
    if aabb.width() < min_extent {
        let cx = (aabb.min.x + aabb.max.x) * 0.5;
        aabb.min.x = cx - min_extent * 0.5;
        aabb.max.x = cx + min_extent * 0.5;
    }
    if aabb.height() < min_extent {
        let cy = (aabb.min.y + aabb.max.y) * 0.5;
        aabb.min.y = cy - min_extent * 0.5;
        aabb.max.y = cy + min_extent * 0.5;
    }
    aabb
}

fn skia_color(c: Rgba) -> SkiaColor {
    SkiaColor::from_rgba(
        c.r.clamp(0.0, 1.0),
        c.g.clamp(0.0, 1.0),
        c.b.clamp(0.0, 1.0),
        c.a.clamp(0.0, 1.0),
    )
    .unwrap_or(SkiaColor::TRANSPARENT)
}

fn straight_rgba_to_premul_pixmap(
    width: u32,
    height: u32,
    straight_rgba: &[u8],
) -> Result<Pixmap, String> {
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| "Rasterize failed: invalid source image size".to_string())?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Rasterize failed: image size overflow".to_string())?;
    if straight_rgba.len() < expected {
        return Err("Rasterize failed: truncated source image buffer".to_string());
    }
    let dst = pixmap.data_mut();
    for (src, out) in straight_rgba[..expected]
        .chunks_exact(4)
        .zip(dst.chunks_exact_mut(4))
    {
        let a = src[3] as u16;
        if a == 0 {
            out.copy_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.copy_from_slice(src);
        } else {
            out[0] = ((src[0] as u16 * a + 127) / 255) as u8;
            out[1] = ((src[1] as u16 * a + 127) / 255) as u8;
            out[2] = ((src[2] as u16 * a + 127) / 255) as u8;
            out[3] = src[3];
        }
    }
    Ok(pixmap)
}

fn box_world_transform(
    transform: Transform2D,
    local_w: f32,
    local_h: f32,
    src_w: f32,
    src_h: f32,
) -> SkiaTransform {
    let abs_w = (local_w * transform.scale.x).abs().max(1e-3);
    let abs_h = (local_h * transform.scale.y).abs().max(1e-3);
    let center_x = transform.translation.x + local_w * 0.5;
    let center_y = transform.translation.y + local_h * 0.5;
    let rot_deg = if transform.rotation.is_finite() {
        transform.rotation.to_degrees()
    } else {
        0.0
    };
    SkiaTransform::from_scale(abs_w / src_w.max(1e-3), abs_h / src_h.max(1e-3))
        .post_translate(-abs_w * 0.5, -abs_h * 0.5)
        .post_rotate(rot_deg)
        .post_translate(center_x, center_y)
}

fn draw_image(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    width: f32,
    height: f32,
    image: &DecodedSourceImage,
    opacity: f32,
) -> Result<(), String> {
    if image.width == 0 || image.height == 0 || opacity <= 0.0 {
        return Ok(());
    }
    let src_pixmap = straight_rgba_to_premul_pixmap(image.width, image.height, &image.rgba)?;
    let world_xform = box_world_transform(
        transform,
        width,
        height,
        image.width as f32,
        image.height as f32,
    );
    let full_xform = world_xform.post_concat(ctx.world_to_pixel_transform());
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };
    pixmap.draw_pixmap(0, 0, src_pixmap.as_ref(), &paint, full_xform, None);
    Ok(())
}

const COMIC_ROUND_SEGMENTS: usize = 6;

fn draw_comic_grid(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    grid: &ComicGrid,
    sources: &HashMap<AssetId, DecodedSourceImage>,
) -> Result<(), String> {
    let size = grid.size();
    let pivot = Vec2::new(size.x * 0.5, size.y * 0.5);
    let grid_center = (pivot.x, pivot.y);
    let eval = grid.evaluate();
    let draw_stroke = grid.border_width > 0.0 && grid.stroke.a > 0.001;
    let radius = grid.corner_radius.max(0.0);

    for leaf in &eval.leaves {
        if leaf.polygon.len() < 3 {
            continue;
        }
        let half_stroke = (grid.border_width * 0.5).max(0.0);
        let inset = inset_poly(&leaf.polygon, half_stroke);
        let poly_slice: &[(f32, f32)] = if inset.len() >= 3 {
            &inset
        } else {
            &leaf.polygon
        };
        if poly_slice.len() < 3 {
            continue;
        }

        let poly_owned = poly_slice.to_vec();
        let rounded;
        let draw_poly: &[(f32, f32)] = if radius > 0.5 {
            rounded = round_convex_poly(&poly_owned, radius, COMIC_ROUND_SEGMENTS);
            &rounded
        } else {
            &poly_owned
        };

        if leaf.fill.a > 0.001 {
            if let Some(path) = comic_poly_to_skia_path(ctx, transform, size, draw_poly) {
                let mut paint = Paint::default();
                paint.set_color(skia_color(leaf.fill));
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    SkiaTransform::identity(),
                    None,
                );
            }
        }

        if let Some(asset) = leaf.image_asset {
            if let Some(source) = sources.get(&asset) {
                if let Some(baked) = rasterize_comic_panel_image(
                    &source.rgba,
                    source.width,
                    source.height,
                    poly_slice,
                    grid_center,
                    transform.rotation,
                    leaf.content_offset,
                    leaf.content_scale,
                    MAX_RASTER_EDGE as f32,
                    radius,
                ) {
                    place_baked_comic_panel(pixmap, ctx, transform, pivot, &baked)?;
                }
            }
        }

        if draw_stroke {
            if let Some(path) = comic_poly_to_skia_path(ctx, transform, size, draw_poly) {
                let mut paint = Paint::default();
                paint.set_color(skia_color(grid.stroke));
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: (grid.border_width * ctx.stroke_scale).max(0.5),
                    line_cap: LineCap::Butt,
                    line_join: LineJoin::Miter,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, SkiaTransform::identity(), None);
            }
        }
    }
    Ok(())
}

fn comic_poly_to_skia_path(
    ctx: RasterSpace,
    transform: Transform2D,
    size: Vec2,
    poly: &[(f32, f32)],
) -> Option<Path> {
    if poly.len() < 3 {
        return None;
    }
    let mut pb = PathBuilder::new();
    let first = Vec2::new(poly[0].0, poly[0].1);
    let (x0, y0) = ctx.world_to_pixel(transform.map_point(first, size));
    pb.move_to(x0, y0);
    for &(lx, ly) in &poly[1..] {
        let (x, y) = ctx.world_to_pixel(transform.map_point(Vec2::new(lx, ly), size));
        pb.line_to(x, y);
    }
    pb.close();
    pb.finish()
}

/// Places a panel bake whose AABB is already in rotated grid-local coords.
/// Uses scale + translation only, matching `build_canvas_comic_grid` `map_baked`.
fn place_baked_comic_panel(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    pivot: Vec2,
    baked: &crate::comic::BakedComicPanel,
) -> Result<(), String> {
    if baked.width == 0 || baked.height == 0 {
        return Ok(());
    }
    let (rxmin, rymin, rxmax, rymax) = baked.aabb;
    let map_baked = |rx: f32, ry: f32| -> Vec2 {
        Vec2::new(
            (rx - pivot.x) * transform.scale.x + pivot.x + transform.translation.x,
            (ry - pivot.y) * transform.scale.y + pivot.y + transform.translation.y,
        )
    };
    let p0 = map_baked(rxmin, rymin);
    let p1 = map_baked(rxmax, rymax);
    let min_x = p0.x.min(p1.x);
    let min_y = p0.y.min(p1.y);
    let max_x = p0.x.max(p1.x);
    let max_y = p0.y.max(p1.y);
    let world_w = (max_x - min_x).max(1e-3);
    let world_h = (max_y - min_y).max(1e-3);

    let src_pixmap = straight_rgba_to_premul_pixmap(baked.width, baked.height, &baked.rgba)?;
    let xform =
        SkiaTransform::from_scale(world_w / baked.width as f32, world_h / baked.height as f32)
            .post_translate(min_x, min_y)
            .post_concat(ctx.world_to_pixel_transform());
    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };
    pixmap.draw_pixmap(0, 0, src_pixmap.as_ref(), &paint, xform, None);
    Ok(())
}

fn build_skia_geometry(
    ctx: RasterSpace,
    transform: Transform2D,
    geometry: &duckx_core::PathData,
    pivot: Vec2,
) -> Option<Path> {
    if !geometry.is_valid() {
        return None;
    }
    let mut pb = PathBuilder::new();
    for sp in &geometry.subpaths {
        if sp.points.len() < 2 {
            continue;
        }
        let p0 = sp.points[0].anchor;
        let (sx0, sy0) =
            ctx.world_to_pixel(transform.map_point(Vec2::new(p0.x as f32, p0.y as f32), pivot));
        pb.move_to(sx0, sy0);
        let count = sp.points.len();
        let segments = if sp.closed { count } else { count - 1 };
        for index in 0..segments {
            let current = &sp.points[index];
            let next = &sp.points[(index + 1) % count];
            let next_local = Vec2::new(next.anchor.x as f32, next.anchor.y as f32);
            let (to_x, to_y) = ctx.world_to_pixel(transform.map_point(next_local, pivot));
            if current.handle_out.is_none() && next.handle_in.is_none() {
                pb.line_to(to_x, to_y);
            } else {
                let c1 = current
                    .handle_out
                    .map_or(current.anchor, |off| current.anchor + off);
                let c2 = next.handle_in.map_or(next.anchor, |off| next.anchor + off);
                let (c1x, c1y) = ctx.world_to_pixel(
                    transform.map_point(Vec2::new(c1.x as f32, c1.y as f32), pivot),
                );
                let (c2x, c2y) = ctx.world_to_pixel(
                    transform.map_point(Vec2::new(c2.x as f32, c2.y as f32), pivot),
                );
                pb.cubic_to(c1x, c1y, c2x, c2y, to_x, to_y);
            }
        }
        if sp.closed {
            pb.close();
        }
    }
    pb.finish()
}

fn affine_to_skia(a: Affine) -> SkiaTransform {
    let c = a.as_coeffs();
    SkiaTransform::from_row(
        c[0] as f32,
        c[1] as f32,
        c[2] as f32,
        c[3] as f32,
        c[4] as f32,
        c[5] as f32,
    )
}

fn skia_spread(spread: GradientSpread) -> SkiaSpreadMode {
    match spread {
        GradientSpread::Pad => SkiaSpreadMode::Pad,
        GradientSpread::Reflect => SkiaSpreadMode::Reflect,
        GradientSpread::Repeat => SkiaSpreadMode::Repeat,
    }
}

fn skia_stops(stops: &[GradientStop]) -> Vec<SkiaGradientStop> {
    stops
        .iter()
        .map(|s| SkiaGradientStop::new(s.offset.clamp(0.0, 1.0), skia_color(s.color)))
        .collect()
}

pub(crate) fn is_procedural_paint(paint: &CorePaint) -> bool {
    matches!(
        paint,
        CorePaint::Conic(_) | CorePaint::Diamond(_) | CorePaint::Freeform(_)
    )
}

pub(crate) fn procedural_paint_transform(paint: &CorePaint) -> Option<[f32; 6]> {
    match paint {
        CorePaint::Conic(g) => g.transform,
        CorePaint::Diamond(g) => g.transform,
        CorePaint::Freeform(g) => g.transform,
        _ => None,
    }
}

pub(crate) fn eval_procedural_paint(paint: &CorePaint, p: Vec2) -> Rgba {
    match paint {
        CorePaint::Conic(g) => g.eval_at(p),
        CorePaint::Diamond(g) => g.eval_at(p),
        CorePaint::Freeform(g) => g.eval_at(p),
        _ => paint.representative_rgba(),
    }
}

fn paint_procedural_gradient(
    pixmap: &mut Pixmap,
    skia_path: &Path,
    fill_rule: Option<FillRule>,
    stroke: Option<&Stroke>,
    paint: &CorePaint,
    norm_to_pixel: Affine,
) {
    if !paint.is_visible() {
        return;
    }
    let pb = skia_path.bounds();
    let pad = stroke.map_or(1.5, |s| s.width * 0.5 + 2.0);
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let min_x = (pb.left() - pad).floor().clamp(0.0, pw as f32) as i32;
    let min_y = (pb.top() - pad).floor().clamp(0.0, ph as f32) as i32;
    let max_x = (pb.right() + pad).ceil().clamp(0.0, pw as f32) as i32;
    let max_y = (pb.bottom() + pad).ceil().clamp(0.0, ph as f32) as i32;
    let bw = (max_x - min_x).max(0) as u32;
    let bh = (max_y - min_y).max(0) as u32;
    if bw == 0 || bh == 0 {
        return;
    }

    let grad_to_pixel = norm_to_pixel * opt_affine(procedural_paint_transform(paint));
    let c = grad_to_pixel.as_coeffs();
    let det = c[0] * c[3] - c[1] * c[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return;
    }
    let pixel_to_grad = grad_to_pixel.inverse();

    let Some(mut mask) = Pixmap::new(bw, bh) else {
        return;
    };
    let mut white = Paint::default();
    white.set_color_rgba8(255, 255, 255, 255);
    white.anti_alias = true;
    let mask_ts = SkiaTransform::from_translate(-(min_x as f32), -(min_y as f32));
    if let Some(stroke) = stroke {
        mask.stroke_path(skia_path, &white, stroke, mask_ts, None);
    } else if let Some(rule) = fill_rule {
        mask.fill_path(skia_path, &white, rule, mask_ts, None);
    } else {
        return;
    }

    let dst_w = pixmap.width() as usize;
    let dst_data = pixmap.data_mut();
    let mask_data = mask.data();
    let min_xu = min_x as usize;
    let min_yu = min_y as usize;
    let bwu = bw as usize;

    for ly in 0..(bh as usize) {
        let wy = (min_y as f64) + (ly as f64) + 0.5;
        let row_dst = (min_yu + ly) * dst_w;
        let row_mask = ly * bwu;
        for lx in 0..bwu {
            let ma = mask_data[(row_mask + lx) * 4 + 3];
            if ma == 0 {
                continue;
            }
            let wx = (min_x as f64) + (lx as f64) + 0.5;
            let gp = pixel_to_grad * duckx_geom::Point::new(wx, wy);
            let rgba = eval_procedural_paint(paint, Vec2::new(gp.x as f32, gp.y as f32));
            let sa = rgba.a.clamp(0.0, 1.0) * (f32::from(ma) / 255.0);
            if sa <= 0.0001 {
                continue;
            }
            let sr = rgba.r.clamp(0.0, 1.0) * sa;
            let sg = rgba.g.clamp(0.0, 1.0) * sa;
            let sb = rgba.b.clamp(0.0, 1.0) * sa;
            let di = (row_dst + min_xu + lx) * 4;
            let inv = 1.0 - sa;
            let dr = f32::from(dst_data[di]) / 255.0;
            let dg = f32::from(dst_data[di + 1]) / 255.0;
            let db = f32::from(dst_data[di + 2]) / 255.0;
            let da = f32::from(dst_data[di + 3]) / 255.0;
            dst_data[di] = ((sr + dr * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst_data[di + 1] = ((sg + dg * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst_data[di + 2] = ((sb + db * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst_data[di + 3] = ((sa + da * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
}

fn build_skia_paint(paint: &CorePaint, norm_to_pixel: Affine) -> Option<Paint<'static>> {
    match paint {
        CorePaint::Solid(c) => {
            if c.a <= 0.001 {
                return None;
            }
            let mut p = Paint::default();
            p.set_color(skia_color(*c));
            p.anti_alias = true;
            Some(p)
        }
        CorePaint::Linear(g) => {
            let g = g.sanitized();
            if !g.is_visible() {
                return None;
            }
            let ts = affine_to_skia(norm_to_pixel * opt_affine(g.transform));
            let stops = skia_stops(&g.stops);
            if let Some(shader) = SkiaLinearGradient::new(
                SkiaPoint::from_xy(g.start.x, g.start.y),
                SkiaPoint::from_xy(g.end.x, g.end.y),
                stops,
                skia_spread(g.spread),
                ts,
            ) {
                Some(Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                })
            } else {
                let last = g.stops.last().map(|s| s.color).unwrap_or(Rgba::TRANSPARENT);
                (last.a > 0.001).then(|| {
                    let mut p = Paint::default();
                    p.set_color(skia_color(last));
                    p.anti_alias = true;
                    p
                })
            }
        }
        CorePaint::Radial(g) => {
            let g = g.sanitized();
            if !g.is_visible() {
                return None;
            }
            let ts = affine_to_skia(norm_to_pixel * opt_affine(g.transform));
            let stops = skia_stops(&g.stops);
            if let Some(shader) = SkiaRadialGradient::new(
                SkiaPoint::from_xy(g.focal.x, g.focal.y),
                g.focal_radius.max(0.0),
                SkiaPoint::from_xy(g.center.x, g.center.y),
                g.radius.max(0.0),
                stops,
                skia_spread(g.spread),
                ts,
            ) {
                Some(Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                })
            } else {
                let last = g.stops.last().map(|s| s.color).unwrap_or(Rgba::TRANSPARENT);
                (last.a > 0.001).then(|| {
                    let mut p = Paint::default();
                    p.set_color(skia_color(last));
                    p.anti_alias = true;
                    p
                })
            }
        }
        CorePaint::Conic(_) | CorePaint::Diamond(_) | CorePaint::Freeform(_) => None,
    }
}

fn stroke_skia_path(
    pixmap: &mut Pixmap,
    skia_path: &Path,
    ctx: RasterSpace,
    vector_path: &VectorPath,
    norm_to_pixel: Affine,
    width_multiplier: f32,
) {
    if !vector_path.stroke.is_visible() {
        return;
    }
    let line_cap = match vector_path.stroke_cap {
        duckx_core::StrokeCap::Butt => LineCap::Butt,
        duckx_core::StrokeCap::Round => LineCap::Round,
        duckx_core::StrokeCap::Square => LineCap::Square,
    };
    let line_join = match vector_path.stroke_join {
        duckx_core::StrokeJoin::Miter => LineJoin::Miter,
        duckx_core::StrokeJoin::Round => LineJoin::Round,
        duckx_core::StrokeJoin::Bevel => LineJoin::Bevel,
    };
    let mut stroke = Stroke {
        width: (vector_path.stroke_width * width_multiplier * ctx.stroke_scale).max(0.5),
        line_cap,
        line_join,
        miter_limit: vector_path.stroke_miter_limit.max(1.0),
        ..Stroke::default()
    };
    if vector_path.border_dashed {
        let dash = if vector_path.border_dash_length > 0.0 {
            vector_path.border_dash_length
        } else {
            6.0
        } * ctx.stroke_scale;
        let gap = if vector_path.border_dash_gap > 0.0 {
            vector_path.border_dash_gap
        } else {
            4.0
        } * ctx.stroke_scale;
        stroke.dash = StrokeDash::new(vec![dash.max(0.5), gap.max(0.5)], 0.0);
    }
    if is_procedural_paint(&vector_path.stroke) {
        paint_procedural_gradient(
            pixmap,
            skia_path,
            None,
            Some(&stroke),
            &vector_path.stroke,
            norm_to_pixel,
        );
    } else if let Some(paint) = build_skia_paint(&vector_path.stroke, norm_to_pixel) {
        pixmap.stroke_path(skia_path, &paint, &stroke, SkiaTransform::identity(), None);
    }
}

fn fill_path_with_paint(
    pixmap: &mut Pixmap,
    skia_path: &Path,
    fill_rule: FillRule,
    paint_model: &CorePaint,
    norm_to_pixel: Affine,
) {
    if is_procedural_paint(paint_model) {
        paint_procedural_gradient(
            pixmap,
            skia_path,
            Some(fill_rule),
            None,
            paint_model,
            norm_to_pixel,
        );
    } else if let Some(paint) = build_skia_paint(paint_model, norm_to_pixel) {
        pixmap.fill_path(skia_path, &paint, fill_rule, SkiaTransform::identity(), None);
    }
}

fn draw_path(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    vector_path: &VectorPath,
    fallback_fill: Rgba,
) {
    let resolved = vector_path.resolved_geometry(transform.scale);
    let Some(skia_path) = build_skia_geometry(ctx, transform, &resolved, vector_path.size()) else {
        return;
    };

    let (pw, ph) = paint_box_size(vector_path.size());
    let world_to_pixel = Affine::scale_non_uniform(f64::from(ctx.sx), f64::from(ctx.sy))
        * Affine::translate((
            -f64::from(ctx.world_bounds.min.x),
            -f64::from(ctx.world_bounds.min.y),
        ));
    let norm_to_pixel = world_to_pixel
        * transform.to_affine(vector_path.size())
        * Affine::scale_non_uniform(pw, ph);

    let fill_paint_model = vector_path
        .fill
        .clone()
        .unwrap_or(CorePaint::Solid(fallback_fill));
    let has_fill = fill_paint_model.is_visible();
    let has_stroke = vector_path.stroke_width > 0.0 && vector_path.stroke.is_visible();
    let fill_rule = match resolved.fill_rule {
        duckx_core::FillRule::EvenOdd => FillRule::EvenOdd,
        duckx_core::FillRule::NonZero => FillRule::Winding,
    };

    // Seamless fast path: an opaque closed fill painted over a 2x centered stroke leaves zero AA seam.
    if has_stroke
        && vector_path.stroke_align == StrokeAlign::Outer
        && fill_paint_model.is_fully_opaque()
        && vector_path.all_contours_closed()
    {
        stroke_skia_path(pixmap, &skia_path, ctx, vector_path, norm_to_pixel, 2.0);
        fill_path_with_paint(pixmap, &skia_path, fill_rule, &fill_paint_model, norm_to_pixel);
        return;
    }

    if has_fill {
        fill_path_with_paint(pixmap, &skia_path, fill_rule, &fill_paint_model, norm_to_pixel);
    }

    if has_stroke {
        if vector_path.stroke_align != StrokeAlign::Center {
            if let Some(stroke_geom) = vector_path.resolved_stroke_geometry(transform.scale) {
                if let Some(stroke_skia) =
                    build_skia_geometry(ctx, transform, &stroke_geom, vector_path.size())
                {
                    let stroke_fill_rule = match stroke_geom.fill_rule {
                        duckx_core::FillRule::EvenOdd => FillRule::EvenOdd,
                        duckx_core::FillRule::NonZero => FillRule::Winding,
                    };
                    fill_path_with_paint(
                        pixmap,
                        &stroke_skia,
                        stroke_fill_rule,
                        &vector_path.stroke,
                        norm_to_pixel,
                    );
                }
                return;
            }
        }
        stroke_skia_path(pixmap, &skia_path, ctx, vector_path, norm_to_pixel, 1.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_svg(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    width: f32,
    height: f32,
    bytes: &[u8],
    color: Rgba,
    preserve_colors: bool,
    bounds: Aabb,
) -> Result<(), String> {
    let tree = parse_svg_tree(bytes)?;
    let vb = tree.size();
    let vb_w = vb.width();
    let vb_h = vb.height();
    if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
        return Ok(());
    }

    let world_xform = box_world_transform(transform, width, height, vb_w, vb_h);
    let full_xform = world_xform.post_concat(ctx.world_to_pixel_transform());

    if preserve_colors {
        resvg::render(&tree, full_xform, &mut pixmap.as_mut());
        return Ok(());
    }

    let (px_min_x, px_min_y) = ctx.world_to_pixel(bounds.min);
    let (px_max_x, px_max_y) = ctx.world_to_pixel(bounds.max);
    let min_x = (px_min_x.floor() as i32 - 2).max(0);
    let min_y = (px_min_y.floor() as i32 - 2).max(0);
    let max_x = (px_max_x.ceil() as i32 + 2).min(pixmap.width() as i32);
    let max_y = (px_max_y.ceil() as i32 + 2).min(pixmap.height() as i32);
    if max_x <= min_x || max_y <= min_y {
        return Ok(());
    }

    let scratch_w = (max_x - min_x) as u32;
    let scratch_h = (max_y - min_y) as u32;
    let Some(mut scratch) = Pixmap::new(scratch_w, scratch_h) else {
        return Ok(());
    };
    let scratch_xform = full_xform.post_translate(-(min_x as f32), -(min_y as f32));
    resvg::render(&tree, scratch_xform, &mut scratch.as_mut());

    let tr = (color.r.clamp(0.0, 1.0) * 255.0).round() as u16;
    let tg = (color.g.clamp(0.0, 1.0) * 255.0).round() as u16;
    let tb = (color.b.clamp(0.0, 1.0) * 255.0).round() as u16;
    let ta = (color.a.clamp(0.0, 1.0) * 255.0).round() as u16;
    for px in scratch.data_mut().chunks_exact_mut(4) {
        let mask_a = px[3] as u16;
        if mask_a == 0 || ta == 0 {
            px.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            let out_a = (mask_a * ta + 127) / 255;
            px[0] = ((tr * out_a + 127) / 255) as u8;
            px[1] = ((tg * out_a + 127) / 255) as u8;
            px[2] = ((tb * out_a + 127) / 255) as u8;
            px[3] = out_a as u8;
        }
    }

    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(
        min_x,
        min_y,
        scratch.as_ref(),
        &paint,
        SkiaTransform::identity(),
        None,
    );
    Ok(())
}

fn line_arrow_geometry_world(start: Vec2, end: Vec2, line: &Line) -> Option<(f32, f32, f32, f32)> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = dx.hypot(dy);
    if len <= 0.01 {
        return None;
    }
    let half_len = (line.stroke_width * line.arrow_size_ratio * 0.5).max(0.0);
    let half_w = half_len * 2.0 / 3.0_f32.sqrt();
    Some((dx / len, dy / len, half_len, half_w))
}

fn arrow_triangle_world(
    anchor: Vec2,
    out_x: f32,
    out_y: f32,
    half_len: f32,
    half_w: f32,
) -> [Vec2; 3] {
    let tip = Vec2::new(anchor.x + half_len * out_x, anchor.y + half_len * out_y);
    let base_c = Vec2::new(anchor.x - half_len * out_x, anchor.y - half_len * out_y);
    let left = Vec2::new(base_c.x - out_y * half_w, base_c.y + out_x * half_w);
    let right = Vec2::new(base_c.x + out_y * half_w, base_c.y - out_x * half_w);
    [tip, left, right]
}

fn draw_line(pixmap: &mut Pixmap, ctx: RasterSpace, transform: Transform2D, line: &Line) {
    if line.stroke_width <= 0.0 || line.stroke.a <= 0.001 {
        return;
    }
    let (w_start, w_end) = line.world_endpoints(transform);
    let (sx, sy) = ctx.world_to_pixel(w_start);
    let (ex, ey) = ctx.world_to_pixel(w_end);

    let mut pb = PathBuilder::new();
    pb.move_to(sx, sy);
    if (ex - sx).hypot(ey - sy) <= 1e-3 {
        pb.line_to(sx + 0.01, sy);
    } else {
        pb.line_to(ex, ey);
    }
    let mut paint = Paint::default();
    paint.set_color(skia_color(line.stroke));
    paint.anti_alias = true;

    if let Some(path) = pb.finish() {
        let mut stroke = Stroke {
            width: (line.stroke_width * ctx.stroke_scale).max(0.5),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if line.stroke_dashed {
            let dash = if line.stroke_dash_length > 0.0 {
                line.stroke_dash_length
            } else {
                6.0
            } * ctx.stroke_scale;
            let gap = if line.stroke_dash_gap > 0.0 {
                line.stroke_dash_gap
            } else {
                6.0
            } * ctx.stroke_scale;
            stroke.dash = StrokeDash::new(vec![dash.max(1.0), gap.max(1.0)], 0.0);
        }
        pixmap.stroke_path(&path, &paint, &stroke, SkiaTransform::identity(), None);
    }

    if (line.arrow_start || line.arrow_end)
        && let Some((ux, uy, half_len, half_w)) = line_arrow_geometry_world(w_start, w_end, line)
        && half_len > 0.0
    {
        let mut fill_tri = |tri: [Vec2; 3]| {
            let mut pb = PathBuilder::new();
            let (x0, y0) = ctx.world_to_pixel(tri[0]);
            let (x1, y1) = ctx.world_to_pixel(tri[1]);
            let (x2, y2) = ctx.world_to_pixel(tri[2]);
            pb.move_to(x0, y0);
            pb.line_to(x1, y1);
            pb.line_to(x2, y2);
            pb.close();
            if let Some(tri_path) = pb.finish() {
                pixmap.fill_path(
                    &tri_path,
                    &paint,
                    FillRule::Winding,
                    SkiaTransform::identity(),
                    None,
                );
            }
        };
        if line.arrow_start {
            fill_tri(arrow_triangle_world(w_start, -ux, -uy, half_len, half_w));
        }
        if line.arrow_end {
            fill_tri(arrow_triangle_world(w_end, ux, uy, half_len, half_w));
        }
    }
}

fn draw_flow(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    points: &[Vec2; 4],
    stroke_color: Rgba,
    stroke_width: f32,
    dashed: bool,
    dash_length: f32,
    dash_gap: f32,
    arrow_start: bool,
    arrow_end: bool,
    arrow_size_ratio: f32,
) {
    if stroke_width <= 0.0 || stroke_color.a <= 0.001 {
        return;
    }
    let pix = points.map(|p| ctx.world_to_pixel(p));
    let mut pb = PathBuilder::new();
    pb.move_to(pix[0].0, pix[0].1);
    pb.cubic_to(pix[1].0, pix[1].1, pix[2].0, pix[2].1, pix[3].0, pix[3].1);
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(skia_color(stroke_color));
    paint.anti_alias = true;
    let mut stroke = Stroke {
        width: (stroke_width * ctx.stroke_scale).max(0.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if dashed {
        let scale = ctx.stroke_scale;
        stroke.dash = StrokeDash::new(
            vec![(dash_length.max(1.0)) * scale, (dash_gap.max(1.0)) * scale],
            0.0,
        );
    }
    pixmap.stroke_path(&path, &paint, &stroke, SkiaTransform::identity(), None);
    let mut arrow = |from: (f32, f32), to: (f32, f32)| {
        let dx = to.0 - from.0;
        let dy = to.1 - from.1;
        let len = dx.hypot(dy);
        if len <= 0.01 {
            return;
        }
        let half = stroke.width * arrow_size_ratio * 0.5;
        if half <= 0.0 {
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let tip = (to.0 + half * ux, to.1 + half * uy);
        let base = (to.0 - half * ux, to.1 - half * uy);
        let wing = half * 2.0 / 3.0_f32.sqrt();
        let mut pb = PathBuilder::new();
        pb.move_to(tip.0, tip.1);
        pb.line_to(base.0 - uy * wing, base.1 + ux * wing);
        pb.line_to(base.0 + uy * wing, base.1 - ux * wing);
        pb.close();
        if let Some(tri) = pb.finish() {
            pixmap.fill_path(
                &tri,
                &paint,
                FillRule::Winding,
                SkiaTransform::identity(),
                None,
            );
        }
    };
    if arrow_start {
        arrow(pix[1], pix[0]);
    }
    if arrow_end {
        arrow(pix[2], pix[3]);
    }
}

fn draw_flow_pin(pixmap: &mut Pixmap, ctx: RasterSpace, at: Vec2, index: u32, color: Rgba) {
    let (x, y) = ctx.world_to_pixel(at);
    let radius = (6.0 * ctx.stroke_scale).clamp(4.0, 14.0);
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(skia_color(Rgba::new(1.0, 1.0, 1.0, 1.0)));
    if let Some(disc) = PathBuilder::from_circle(x, y, radius * 0.72) {
        pixmap.fill_path(
            &disc,
            &paint,
            FillRule::Winding,
            SkiaTransform::identity(),
            None,
        );
    }
    paint.set_color(skia_color(color));
    if let Some(ring) = PathBuilder::from_circle(x, y, radius) {
        let stroke = Stroke {
            width: (2.0 * ctx.stroke_scale).max(1.0),
            ..Stroke::default()
        };
        pixmap.stroke_path(&ring, &paint, &stroke, SkiaTransform::identity(), None);
    }
    let _ = index;
}

fn draw_ink(pixmap: &mut Pixmap, ctx: RasterSpace, transform: Transform2D, draw: &Draw) {
    for stroke_data in &draw.strokes {
        if stroke_data.points.is_empty() || stroke_data.width <= 0.0 || stroke_data.color.a <= 0.001
        {
            continue;
        }
        let mut pb = PathBuilder::new();
        let (x0, y0) = ctx.world_to_pixel(transform.map_point(stroke_data.points[0], draw.size));
        pb.move_to(x0, y0);
        if stroke_data.points.len() == 1 {
            pb.line_to(x0 + 0.01, y0);
        } else {
            let mut moved = false;
            for &pt in stroke_data.points.iter().skip(1) {
                let (px, py) = ctx.world_to_pixel(transform.map_point(pt, draw.size));
                if (px - x0).hypot(py - y0) > 1e-3 {
                    moved = true;
                }
                pb.line_to(px, py);
            }
            if !moved {
                pb.line_to(x0 + 0.01, y0);
            }
        }
        let Some(path) = pb.finish() else {
            continue;
        };
        let mut paint = Paint::default();
        paint.set_color(skia_color(stroke_data.color));
        paint.anti_alias = true;
        let mut stroke = Stroke {
            width: (stroke_data.width * ctx.stroke_scale).max(0.5),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if stroke_data.dashed {
            let dash = if stroke_data.dash_length > 0.0 {
                stroke_data.dash_length
            } else {
                6.0
            } * ctx.stroke_scale;
            let gap = if stroke_data.dash_gap > 0.0 {
                stroke_data.dash_gap
            } else {
                6.0
            } * ctx.stroke_scale;
            stroke.dash = StrokeDash::new(vec![dash.max(1.0), gap.max(1.0)], 0.0);
        }
        pixmap.stroke_path(&path, &paint, &stroke, SkiaTransform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ascii_grid(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    cells: &[char],
    grid_width: usize,
    grid_height: usize,
    cell_width: f32,
    cell_height: f32,
    font_size: f32,
    color: Rgba,
    bg_color: Rgba,
    padding: f32,
    corner_radius: f32,
    extra_fonts: &[RasterTextFont],
) -> Result<(), String> {
    let gw = grid_width.max(1);
    let gh = grid_height.max(1);
    let cw = cell_width.max(1.0);
    let ch = cell_height.max(1.0);
    let pad = padding.max(0.0);
    let lw = gw as f32 * cw + pad * 2.0;
    let lh = gh as f32 * ch + pad * 2.0;

    if bg_color.a > 0.0 {
        let bg_rect = VectorPath::rectangle(lw, lh, corner_radius.max(0.0));
        let resolved = bg_rect.resolved_geometry(Vec2::new(1.0, 1.0));
        if let Some(path) = build_skia_geometry(ctx, Transform2D::IDENTITY, &resolved, bg_rect.size())
        {
            let mut paint = Paint::default();
            paint.set_color(
                SkiaColor::from_rgba(
                    bg_color.r.clamp(0.0, 1.0),
                    bg_color.g.clamp(0.0, 1.0),
                    bg_color.b.clamp(0.0, 1.0),
                    bg_color.a.clamp(0.0, 1.0),
                )
                .unwrap_or(SkiaColor::TRANSPARENT),
            );
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, SkiaTransform::identity(), None);
        }
    }

    if color.a <= 0.0 || cells.is_empty() {
        return Ok(());
    }

    let pix_w = pixmap.width();
    let pix_h = pixmap.height();
    let pix_data = pixmap.data_mut();
    let sx = ctx.sx;
    let sy = ctx.sy;
    let scale = sx.min(sy).max(1e-3);
    let scaled_font_size = (font_size.max(1.0) * scale).max(1.0);
    let scaled_line_h = (ch.max(font_size.max(1.0)) * scale).max(1.0);
    let base_color = rgba_to_u8(color);
    let clip_x0 = 0i32;
    let clip_y0 = 0i32;
    let clip_x1 = pix_w as i32;
    let clip_y1 = pix_h as i32;

    struct CachedGlyph {
        font_id: cosmic_text::fontdb::ID,
        glyph_id: u16,
        font_size: f32,
        rel_x: f32,
        rel_y: f32,
        font_weight: cosmic_text::Weight,
        flags: CacheKeyFlags,
    }

    with_text_engine(extra_fonts, |font_system, swash_cache| {
        let mut cache: HashMap<char, Vec<CachedGlyph>> = HashMap::new();
        for y in 0..gh {
            let row_base = y * gw;
            if row_base >= cells.len() {
                break;
            }
            let cell_origin_y = (pad + y as f32 * ch) * sy;
            for x in 0..gw {
                let idx = row_base + x;
                let Some(&c) = cells.get(idx) else {
                    break;
                };
                if c == ' ' || c == '\0' {
                    continue;
                }
                let glyphs = cache.entry(c).or_insert_with(|| {
                    let mut buf = cosmic_text::Buffer::new(
                        font_system,
                        cosmic_text::Metrics::new(scaled_font_size, scaled_line_h),
                    );
                    buf.set_hinting(cosmic_text::Hinting::Disabled);
                    buf.set_wrap(cosmic_text::Wrap::None);
                    let mut s = [0u8; 4];
                    let text_str = c.encode_utf8(&mut s);
                    let attrs = cosmic_text::Attrs::new()
                        .family(cosmic_text::Family::Name("CaskaydiaMono Nerd Font Mono"));
                    buf.set_text(text_str, &attrs, cosmic_text::Shaping::Advanced, None);
                    buf.shape_until_scroll(font_system, false);
                    let mut out = Vec::new();
                    for run in buf.layout_runs() {
                        for glyph in run.glyphs {
                            let mut flags = glyph.cache_key_flags;
                            flags.insert(CacheKeyFlags::DISABLE_HINTING);
                            let x_off = glyph.font_size * glyph.x_offset;
                            let y_off = glyph.font_size * glyph.y_offset;
                            out.push(CachedGlyph {
                                font_id: glyph.font_id,
                                glyph_id: glyph.glyph_id,
                                font_size: glyph.font_size,
                                rel_x: glyph.x + x_off,
                                rel_y: run.line_y + glyph.y - y_off,
                                font_weight: glyph.font_weight,
                                flags,
                            });
                        }
                    }
                    out
                });
                let cell_origin_x = (pad + x as f32 * cw) * sx;
                for g in glyphs.iter() {
                    let (cache_key, px_x, px_y) = CacheKey::new(
                        g.font_id,
                        g.glyph_id,
                        g.font_size,
                        (cell_origin_x + g.rel_x, cell_origin_y + g.rel_y),
                        g.font_weight,
                        g.flags,
                    );
                    let Some(img) = swash_cache.get_image(font_system, cache_key) else {
                        continue;
                    };
                    blend_swash_glyph(
                        pix_data,
                        pix_w,
                        img,
                        px_x + img.placement.left,
                        px_y - img.placement.top,
                        base_color,
                        clip_x0,
                        clip_y0,
                        clip_x1,
                        clip_y1,
                    );
                }
            }
        }
    })
}

fn draw_text(
    pixmap: &mut Pixmap,
    ctx: RasterSpace,
    transform: Transform2D,
    text: &Text,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> Result<(), String> {
    let abs_w = (text.width * transform.scale.x).abs();
    let abs_h = (text.height * transform.scale.y).abs();
    if abs_w <= 0.0 || abs_h <= 0.0 {
        return Ok(());
    }

    let center_x = transform.translation.x + text.width * 0.5;
    let center_y = transform.translation.y + text.height * 0.5;
    let box_world = Transform2D {
        translation: Vec2::new(center_x - abs_w * 0.5, center_y - abs_h * 0.5),
        rotation: 0.0,
        scale: Vec2::new(1.0, 1.0),
    };

    let (box_x, box_y) = ctx.world_to_pixel(box_world.translation);
    let box_w = abs_w * ctx.sx;
    let box_h = abs_h * ctx.sy;

    // Background fill.
    if text.fill.a > 0.001 {
        let rect = VectorPath::rectangle(abs_w, abs_h, text.corner_radius);
        let resolved = rect.resolved_geometry(box_world.scale);
        if let Some(fill_path) = build_skia_geometry(ctx, box_world, &resolved, rect.size()) {
            let mut paint = Paint::default();
            paint.set_color(skia_color(text.fill));
            paint.anti_alias = true;
            pixmap.fill_path(
                &fill_path,
                &paint,
                FillRule::Winding,
                SkiaTransform::identity(),
                None,
            );
        }
    }

    // Border stroke.
    if text.stroke_width > 0.0 && text.stroke.a > 0.001 {
        let mut paint = Paint::default();
        paint.set_color(skia_color(text.stroke));
        paint.anti_alias = true;
        if text.border_dashed {
            let rect = VectorPath::rectangle(abs_w, abs_h, text.corner_radius);
            let resolved = rect.resolved_geometry(box_world.scale);
            if let Some(border_path) = build_skia_geometry(ctx, box_world, &resolved, rect.size()) {
                let dash = if text.border_dash_length > 0.0 {
                    text.border_dash_length
                } else {
                    6.0
                } * ctx.stroke_scale;
                let gap = if text.border_dash_gap > 0.0 {
                    text.border_dash_gap
                } else {
                    4.0
                } * ctx.stroke_scale;
                let stroke = Stroke {
                    width: (text.stroke_width * ctx.stroke_scale).max(0.5),
                    dash: StrokeDash::new(vec![dash.max(0.5), gap.max(0.5)], 0.0),
                    ..Stroke::default()
                };
                pixmap.stroke_path(
                    &border_path,
                    &paint,
                    &stroke,
                    SkiaTransform::identity(),
                    None,
                );
            }
        } else {
            let inset = (text.stroke_width * 0.5)
                .min(abs_w * 0.5 - 0.25)
                .min(abs_h * 0.5 - 0.25)
                .max(0.0);
            let inner_w = (abs_w - inset * 2.0).max(0.5);
            let inner_h = (abs_h - inset * 2.0).max(0.5);
            let inner_r = (text.corner_radius - inset).max(0.0);
            let inner_rect = VectorPath::rectangle(inner_w, inner_h, inner_r);
            let inner_world = Transform2D {
                translation: Vec2::new(
                    box_world.translation.x + inset,
                    box_world.translation.y + inset,
                ),
                rotation: 0.0,
                scale: Vec2::new(1.0, 1.0),
            };
            let resolved = inner_rect.resolved_geometry(inner_world.scale);
            if let Some(border_path) =
                build_skia_geometry(ctx, inner_world, &resolved, inner_rect.size())
            {
                let stroke = Stroke {
                    width: (text.stroke_width * ctx.stroke_scale).max(0.5),
                    ..Stroke::default()
                };
                pixmap.stroke_path(
                    &border_path,
                    &paint,
                    &stroke,
                    SkiaTransform::identity(),
                    None,
                );
            }
        }
    }

    if text.content.is_empty() || text.font_size <= 0.0 {
        return Ok(());
    }

    let font_size_px = (text.font_size * ctx.stroke_scale).max(1.0);
    let pad_x_px = text.padding.max(0.0) * ctx.stroke_scale;
    let pad_y_px = text.padding.max(0.0) * 0.6 * ctx.stroke_scale;
    let scale = ctx.stroke_scale.max(0.01);

    let clip_x0 = (box_x.floor() as i32).max(0);
    let clip_y0 = (box_y.floor() as i32).max(0);
    let clip_x1 = ((box_x + box_w).ceil() as i32).min(pixmap.width() as i32);
    let clip_y1 = ((box_y + box_h).ceil() as i32).min(pixmap.height() as i32);
    if clip_x1 <= clip_x0 || clip_y1 <= clip_y0 {
        return Ok(());
    }

    let runs = text.resolved_runs();
    if runs.is_empty() {
        return Ok(());
    }

    with_text_engine(extra_fonts, |font_system, swash_cache| {
        let buffer = build_text_buffer(font_system, text, default_font_family);
        let pix_w = pixmap.width();
        let pix_data = pixmap.data_mut();
        let origin_x = box_x + pad_x_px;
        let origin_y = box_y + pad_y_px;
        let strike_thickness = (1.0 * scale).max(font_size_px * 0.06);

        for run in buffer.layout_runs() {
            let mut strike_span: Option<(usize, f32, f32)> = None;

            for glyph in run.glyphs {
                let run_style = runs.get(glyph.metadata);
                let base_color = glyph
                    .color_opt
                    .map(from_cosmic_color)
                    .or_else(|| run_style.map(|r| rgba_to_u8(r.color)))
                    .unwrap_or_else(|| rgba_to_u8(text.color));

                if run_style.is_some_and(|r| r.strikethrough) {
                    let gx0 = origin_x + glyph.x * scale;
                    let gx1 = gx0 + glyph.w.max(0.0) * scale;
                    match &mut strike_span {
                        Some((meta, min_x, max_x)) if *meta == glyph.metadata => {
                            *min_x = min_x.min(gx0);
                            *max_x = max_x.max(gx1);
                        }
                        Some((meta, min_x, max_x)) => {
                            let prev_color = runs
                                .get(*meta)
                                .map(|r| rgba_to_u8(r.color))
                                .unwrap_or(base_color);
                            fill_premul_rect_clipped(
                                pix_data,
                                pix_w,
                                *min_x,
                                origin_y + run.line_y * scale - font_size_px * 0.3,
                                *max_x - *min_x,
                                strike_thickness,
                                prev_color,
                                clip_x0,
                                clip_y0,
                                clip_x1,
                                clip_y1,
                            );
                            *meta = glyph.metadata;
                            *min_x = gx0;
                            *max_x = gx1;
                        }
                        None => {
                            strike_span = Some((glyph.metadata, gx0, gx1));
                        }
                    }
                } else if let Some((meta, min_x, max_x)) = strike_span.take() {
                    let prev_color = runs
                        .get(meta)
                        .map(|r| rgba_to_u8(r.color))
                        .unwrap_or(base_color);
                    fill_premul_rect_clipped(
                        pix_data,
                        pix_w,
                        min_x,
                        origin_y + run.line_y * scale - font_size_px * 0.3,
                        max_x - min_x,
                        strike_thickness,
                        prev_color,
                        clip_x0,
                        clip_y0,
                        clip_x1,
                        clip_y1,
                    );
                }

                let mut flags = glyph.cache_key_flags;
                flags.insert(CacheKeyFlags::DISABLE_HINTING);
                let x_off = glyph.font_size * glyph.x_offset;
                let y_off = glyph.font_size * glyph.y_offset;
                let (cache_key, px_x, px_y) = CacheKey::new(
                    glyph.font_id,
                    glyph.glyph_id,
                    glyph.font_size * scale,
                    (
                        origin_x + (glyph.x + x_off) * scale,
                        origin_y + (run.line_y + glyph.y - y_off) * scale,
                    ),
                    glyph.font_weight,
                    flags,
                );
                let Some(img) = swash_cache.get_image(font_system, cache_key) else {
                    continue;
                };
                blend_swash_glyph(
                    pix_data,
                    pix_w,
                    img,
                    px_x + img.placement.left,
                    px_y - img.placement.top,
                    base_color,
                    clip_x0,
                    clip_y0,
                    clip_x1,
                    clip_y1,
                );
            }

            if let Some((meta, min_x, max_x)) = strike_span.take() {
                let color = runs
                    .get(meta)
                    .map(|r| rgba_to_u8(r.color))
                    .unwrap_or_else(|| rgba_to_u8(text.color));
                fill_premul_rect_clipped(
                    pix_data,
                    pix_w,
                    min_x,
                    origin_y + run.line_y * scale - font_size_px * 0.3,
                    max_x - min_x,
                    strike_thickness,
                    color,
                    clip_x0,
                    clip_y0,
                    clip_x1,
                    clip_y1,
                );
            }
        }
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{DrawStroke, PathPoint, TextSpan};

    fn solid_png_bytes(width: u32, height: u32, rgba: [u8; 4]) -> Arc<[u8]> {
        let img = RgbaImage::from_pixel(width, height, image::Rgba(rgba));
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        Arc::from(cursor.into_inner())
    }

    fn bundled_google_sans() -> Vec<RasterTextFont> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/fonts/Google_Sans/GoogleSans-Regular.ttf");
        std::fs::read(path).ok().into_iter().collect()
    }

    #[test]
    fn rasterize_items_plain_vector_is_about_two_pixels_per_unit() {
        let mut rect = VectorPath::rectangle(100.0, 40.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let out = rasterize_items(&[item], RasterFormat::Png, &[]).unwrap();
        assert_eq!((out.pixel_width, out.pixel_height), (200, 80));
        assert_ne!(out.pixel_width.max(out.pixel_height), 100);
    }

    #[test]
    fn composites_image_over_path_preserving_z_order_and_stroke_overhang() {
        let mut rect = VectorPath::rectangle(100.0, 80.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 0.0, 1.0, 0.5)));
        rect.stroke = duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0));
        rect.stroke_width = 10.0;

        let path_item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let image_item = RasterItem {
            transform: Transform2D {
                translation: Vec2::new(40.0, 20.0),
                ..Transform2D::IDENTITY
            },
            kind: RasterItemKind::Image {
                width: 40.0,
                height: 40.0,
                bytes: solid_png_bytes(40, 40, [0, 255, 0, 255]),
                decoded: None,
                opacity: 1.0,
            },
        };

        let out = rasterize_items(&[path_item, image_item], RasterFormat::Png, &[]).unwrap();
        // Stroke overhang (stroke_width = 10 -> +6px per side) expands bounds beyond 100x80.
        assert!(out.world_bounds.min.x < 0.0);
        assert!(out.world_bounds.max.x > 100.0);

        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (out.pixel_width, out.pixel_height));

        // Top-left stroke region should have strong red channel and not be clipped.
        let sx = out.pixel_width as f32 / out.world_bounds.width();
        let sy = out.pixel_height as f32 / out.world_bounds.height();
        let stroke_px = decoded.get_pixel(
            ((0.0 - out.world_bounds.min.x) * sx).round() as u32,
            ((0.0 - out.world_bounds.min.y) * sy).round() as u32,
        );
        assert!(
            stroke_px[0] > 200 && stroke_px[3] > 200,
            "stroke={stroke_px:?}"
        );

        // Center of the green image on top should be opaque green.
        let img_px = decoded.get_pixel(
            ((60.0 - out.world_bounds.min.x) * sx).round() as u32,
            ((40.0 - out.world_bounds.min.y) * sy).round() as u32,
        );
        assert_eq!(img_px.0, [0, 255, 0, 255]);
    }

    #[test]
    fn rotated_image_and_rounded_dashed_path_expand_bounds() {
        let mut rect = VectorPath::rectangle(80.0, 40.0, 12.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.8, 0.2, 0.9, 1.0)));
        rect.stroke = duckx_core::Paint::Solid(Rgba::new(0.1, 0.1, 0.1, 1.0));
        rect.stroke_width = 4.0;
        rect.border_dashed = true;

        let path_item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let img_item = RasterItem {
            transform: Transform2D {
                translation: Vec2::new(10.0, 0.0),
                rotation: std::f32::consts::FRAC_PI_4,
                scale: Vec2::new(1.0, 1.0),
            },
            kind: RasterItemKind::Image {
                width: 60.0,
                height: 20.0,
                bytes: solid_png_bytes(60, 20, [255, 220, 0, 255]),
                decoded: None,
                opacity: 1.0,
            },
        };

        let out = rasterize_items(&[path_item, img_item], RasterFormat::Png, &[]).unwrap();
        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (out.pixel_width, out.pixel_height));
        assert!(out.world_bounds.width() > 80.0);
        assert!(out.world_bounds.height() > 40.0);
        // Verify non-empty pixels exist.
        assert!(decoded.pixels().any(|p| p[3] > 0));
    }

    #[test]
    fn rasterizes_text_with_background_border_spans_and_strikethrough() {
        let mut text = Text::new("Hello Duckx");
        text.width = 220.0;
        text.height = 64.0;
        text.fill = Rgba::new(0.95, 0.95, 0.95, 1.0);
        text.stroke = Rgba::new(0.2, 0.2, 0.8, 1.0);
        text.stroke_width = 2.0;
        text.color = Rgba::new(0.05, 0.05, 0.05, 1.0);
        text.spans = vec![TextSpan {
            start: 6,
            end: 11,
            color: Some(Rgba::new(0.9, 0.1, 0.1, 1.0)),
            weight: Some(700.0),
            italic: None,
            strikethrough: Some(true),
        }];

        let fonts = bundled_google_sans();
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Text {
                text,
                default_font_family: "Google Sans".to_string(),
            },
        };

        let out = rasterize_items(&[item], RasterFormat::Png, &fonts).unwrap();
        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();

        // Expect background pixels, border pixels, dark text pixels, and red span pixels.
        let has_red_span = decoded
            .pixels()
            .any(|p| p[0] > 180 && p[1] < 100 && p[2] < 100 && p[3] > 200);
        let has_dark_glyph = decoded
            .pixels()
            .any(|p| p[0] < 60 && p[1] < 60 && p[2] < 60 && p[3] > 200);
        assert!(
            has_red_span,
            "expected red styled span or strikethrough pixels"
        );
        assert!(has_dark_glyph, "expected dark glyph pixels");
    }

    #[test]
    fn rasterizes_svg_line_arrow_and_draw_strokes() {
        let svg_bytes: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="#ff0000"/></svg>"##
                .as_slice(),
        );
        let svg_preserved = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Svg {
                width: 40.0,
                height: 40.0,
                bytes: Arc::clone(&svg_bytes),
                color: Rgba::new(0.0, 0.0, 1.0, 1.0),
                preserve_colors: true,
            },
        };
        let svg_tinted = RasterItem {
            transform: Transform2D {
                translation: Vec2::new(60.0, 0.0),
                ..Transform2D::IDENTITY
            },
            kind: RasterItemKind::Svg {
                width: 40.0,
                height: 40.0,
                bytes: svg_bytes,
                color: Rgba::new(0.0, 0.0, 1.0, 1.0),
                preserve_colors: false,
            },
        };

        let (mut line, line_origin) = Line::from_endpoints(
            Vec2::new(0.0, 60.0),
            Vec2::new(100.0, 60.0),
            Rgba::new(0.0, 0.8, 0.2, 1.0),
            4.0,
        );
        line.arrow_end = true;
        let line_item = RasterItem {
            transform: Transform2D {
                translation: line_origin,
                ..Transform2D::IDENTITY
            },
            kind: RasterItemKind::Line(line),
        };

        let (draw, draw_origin) = Draw::from_stroke(DrawStroke {
            points: vec![Vec2::new(10.0, 80.0), Vec2::new(90.0, 95.0)],
            color: Rgba::new(0.9, 0.5, 0.0, 1.0),
            width: 6.0,
            dashed: false,
            dash_length: 6.0,
            dash_gap: 6.0,
        })
        .unwrap();
        let draw_item = RasterItem {
            transform: Transform2D {
                translation: draw_origin,
                ..Transform2D::IDENTITY
            },
            kind: RasterItemKind::Draw(draw),
        };

        let out = rasterize_items(
            &[svg_preserved, svg_tinted, line_item, draw_item],
            RasterFormat::Png,
            &[],
        )
        .unwrap();
        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let has_red = decoded
            .pixels()
            .any(|p| p[0] > 200 && p[1] < 40 && p[2] < 40);
        let has_blue = decoded
            .pixels()
            .any(|p| p[2] > 200 && p[0] < 40 && p[1] < 40);
        let has_green = decoded.pixels().any(|p| p[1] > 170 && p[0] < 40);
        let has_orange = decoded
            .pixels()
            .any(|p| p[0] > 200 && p[1] > 100 && p[2] < 40);
        assert!(has_red && has_blue && has_green && has_orange);
    }

    #[test]
    fn encodes_all_formats_and_composites_jpeg_against_white() {
        let mut path = VectorPath::from_parts(
            vec![
                PathPoint::corner(Vec2::new(20.0, 0.0)),
                PathPoint::corner(Vec2::new(40.0, 40.0)),
                PathPoint::corner(Vec2::new(0.0, 40.0)),
            ],
            true,
        );
        path.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.0, 0.4, 1.0, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path,
                fallback_fill: Rgba::BLACK,
            },
        };

        for format in RasterFormat::ALL {
            let out = rasterize_items(std::slice::from_ref(&item), format, &[]).unwrap();
            let decoded = crate::decode_image_bytes(&out.encoded_bytes)
                .unwrap_or_else(|err| panic!("failed decoding {format:?}: {err}"));
            assert_eq!((decoded.width, decoded.height), (out.pixel_width, out.pixel_height));

            // Top-left pixel `(0, 0)` is outside the triangle.
            let corner = &decoded.rgba[0..4];
            if format == RasterFormat::Jpeg {
                assert!(
                    corner[0] > 245 && corner[1] > 245 && corner[2] > 245,
                    "JPEG transparent corner should be white, got {corner:?}"
                );
            } else {
                assert_eq!(corner[3], 0, "{format:?} corner should stay transparent");
            }
        }
    }

    #[test]
    fn rasterizes_comic_grid_fill_and_optional_panel_image() {
        let mut grid = ComicGrid::with_size(120.0, 80.0);
        grid.fill = Rgba::new(0.2, 0.4, 0.9, 1.0);
        grid.stroke = Rgba::new(0.05, 0.05, 0.05, 1.0);
        grid.border_width = 4.0;
        grid.corner_radius = 0.0;
        grid.gap = 0.0;

        let asset = AssetId::from_digest([7; 32]);
        assert!(grid.set_leaf_image(0, Some(asset)));

        let mut sources = HashMap::new();
        sources.insert(
            asset,
            ComicRasterSource {
                bytes: solid_png_bytes(8, 8, [255, 40, 40, 255]),
                decoded: None,
            },
        );

        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::ComicGrid { grid, sources },
        };
        let out = rasterize_items(&[item], RasterFormat::Png, &[]).unwrap();
        assert!(out.pixel_width > 0);
        assert!(out.pixel_height > 0);
        assert!(!out.encoded_bytes.is_empty());
        assert!(out.world_bounds.width() >= 120.0 - 1e-3);
        assert!(out.world_bounds.height() >= 80.0 - 1e-3);

        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (out.pixel_width, out.pixel_height));
        // Panel image covers the fill; assert the baked source color reaches the pixmap.
        let has_red_panel = decoded
            .pixels()
            .any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80 && p[3] > 200);
        assert!(has_red_panel, "expected comic panel image pixels");
        let has_stroke = decoded
            .pixels()
            .any(|p| p[0] < 40 && p[1] < 40 && p[2] < 40 && p[3] > 200);
        assert!(has_stroke, "expected comic border stroke pixels");
    }

    #[test]
    fn rasterizes_comic_grid_per_panel_fills_and_transparent_override() {
        let mut grid = ComicGrid::with_size(120.0, 80.0);
        grid.fill = Rgba::new(0.2, 0.8, 0.3, 1.0);
        grid.stroke = Rgba::new(0.0, 0.0, 0.0, 0.0);
        grid.border_width = 0.0;
        grid.corner_radius = 0.0;
        grid.gap = 0.0;
        grid.root
            .split_leaf(0, true, 0.0, 0.5, &mut grid.next_node_id)
            .unwrap();
        let eval = grid.evaluate();
        let left_id = eval.leaves[0].node_id;
        let right_id = eval.leaves[1].node_id;
        assert!(grid.set_leaf_fill(left_id, Some(Rgba::new(1.0, 0.0, 0.0, 1.0))));
        assert!(grid.set_leaf_fill(right_id, Some(Rgba::new(0.0, 0.0, 1.0, 0.0))));

        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::ComicGrid {
                grid,
                sources: HashMap::new(),
            },
        };
        let out = rasterize_items(&[item], RasterFormat::Png, &[]).unwrap();
        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let mid_y = decoded.height() / 2;
        let left_px = decoded.get_pixel(decoded.width() / 4, mid_y);
        let right_px = decoded.get_pixel(decoded.width() * 3 / 4, mid_y);
        assert!(
            left_px[0] > 220 && left_px[1] < 30 && left_px[2] < 30 && left_px[3] > 220,
            "expected opaque red left panel, got {left_px:?}"
        );
        assert_eq!(
            right_px[3], 0,
            "expected transparent right panel override, got {right_px:?}"
        );
    }

    #[test]
    fn rasterized_donut_ring_leaves_hole_center_transparent() {
        use duckx_geom::{FillRule as GeomFillRule, PathAnchor, PathData, Point, SubPath};
        let outer = SubPath::new(
            vec![
                PathAnchor::corner(Point::new(0.0, 0.0)),
                PathAnchor::corner(Point::new(80.0, 0.0)),
                PathAnchor::corner(Point::new(80.0, 80.0)),
                PathAnchor::corner(Point::new(0.0, 80.0)),
            ],
            true,
        );
        let hole = SubPath::new(
            vec![
                PathAnchor::corner(Point::new(20.0, 20.0)),
                PathAnchor::corner(Point::new(60.0, 20.0)),
                PathAnchor::corner(Point::new(60.0, 60.0)),
                PathAnchor::corner(Point::new(20.0, 60.0)),
            ],
            true,
        );
        let mut donut =
            VectorPath::from_geometry(PathData::new(vec![outer, hole], GeomFillRule::EvenOdd));
        donut.fill = Some(duckx_core::Paint::Solid(Rgba::new(1.0, 0.2, 0.1, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: donut,
                fallback_fill: Rgba::BLACK,
            },
        };
        let out = rasterize_items(&[item], RasterFormat::Png, &[]).unwrap();
        let decoded = image::load_from_memory(&out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let center = decoded
            .get_pixel(out.pixel_width / 2, out.pixel_height / 2)
            .0;
        assert_eq!(center[3], 0, "donut hole center must be transparent");
        let ring = decoded
            .get_pixel(out.pixel_width / 8, out.pixel_height / 2)
            .0;
        assert_eq!(ring[3], 255, "donut ring must be opaque");
    }

    #[test]
    fn rasterize_items_masked_rgba_clips_path_to_triangle_mask() {
        use duckx_geom::{FillRule as GeomFillRule, PathAnchor, PathData, Point, SubPath};
        let mut rect = VectorPath::rectangle(100.0, 100.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.1, 0.6, 0.95, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let triangle = PathData::single(
            SubPath::new(
                vec![
                    PathAnchor::corner(Point::new(50.0, 10.0)),
                    PathAnchor::corner(Point::new(90.0, 90.0)),
                    PathAnchor::corner(Point::new(10.0, 90.0)),
                ],
                true,
            ),
            GeomFillRule::NonZero,
        );
        let baked = rasterize_items_masked_rgba(&[item], &[triangle], 2.0, 1024.0, &[])
            .unwrap()
            .expect("expected clipped output");
        assert!(baked.width > 0 && baked.height > 0);
        // Center of triangle (50, 60) should be opaque; top-left corner (x=0, y=0) outside triangle must be transparent.
        let sample = |wx: f32, wy: f32| -> [u8; 4] {
            let (ax0, ay0, ax1, ay1) = baked.aabb;
            let px = (((wx - ax0) / (ax1 - ax0)) * baked.width as f32)
                .floor()
                .clamp(0.0, (baked.width - 1) as f32) as usize;
            let py = (((wy - ay0) / (ay1 - ay0)) * baked.height as f32)
                .floor()
                .clamp(0.0, (baked.height - 1) as f32) as usize;
            let off = (py * baked.width as usize + px) * 4;
            [
                baked.rgba[off],
                baked.rgba[off + 1],
                baked.rgba[off + 2],
                baked.rgba[off + 3],
            ]
        };
        assert_eq!(sample(50.0, 60.0)[3], 255);
        assert_eq!(sample(12.0, 12.0)[3], 0);
    }

    #[test]
    fn rasterize_items_masked_rgba_intersects_nested_masks() {
        use duckx_geom::{FillRule as GeomFillRule, PathAnchor, PathData, Point, SubPath};
        let rect_mask = |x0: f64, y0: f64, x1: f64, y1: f64| {
            PathData::single(
                SubPath::new(
                    vec![
                        PathAnchor::corner(Point::new(x0, y0)),
                        PathAnchor::corner(Point::new(x1, y0)),
                        PathAnchor::corner(Point::new(x1, y1)),
                        PathAnchor::corner(Point::new(x0, y1)),
                    ],
                    true,
                ),
                GeomFillRule::NonZero,
            )
        };
        let mut rect = VectorPath::rectangle(100.0, 100.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.9, 0.2, 0.3, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let mask_a = rect_mask(0.0, 0.0, 60.0, 100.0);
        let mask_b = rect_mask(40.0, 20.0, 100.0, 80.0);
        let baked = rasterize_items_masked_rgba(&[item], &[mask_a, mask_b], 2.0, 1024.0, &[])
            .unwrap()
            .expect("expected intersected output");
        let (ax0, ay0, ax1, ay1) = baked.aabb;
        // Intersection should tightly wrap [40..60, 20..80] (+AA pad).
        assert!(ax0 >= 37.0 && ax0 <= 41.0, "ax0={ax0}");
        assert!(ax1 >= 59.0 && ax1 <= 63.0, "ax1={ax1}");
        assert!(ay0 >= 17.0 && ay0 <= 21.0, "ay0={ay0}");
        assert!(ay1 >= 79.0 && ay1 <= 83.0, "ay1={ay1}");
    }

    #[test]
    fn rasterize_items_masked_rgba_returns_none_for_disjoint_mask() {
        use duckx_geom::{FillRule as GeomFillRule, PathAnchor, PathData, Point, SubPath};
        let mut rect = VectorPath::rectangle(40.0, 40.0, 0.0);
        rect.fill = Some(duckx_core::Paint::Solid(Rgba::new(0.9, 0.2, 0.3, 1.0)));
        let item = RasterItem {
            transform: Transform2D::IDENTITY,
            kind: RasterItemKind::Path {
                path: rect,
                fallback_fill: Rgba::BLACK,
            },
        };
        let far_mask = PathData::single(
            SubPath::new(
                vec![
                    PathAnchor::corner(Point::new(200.0, 200.0)),
                    PathAnchor::corner(Point::new(250.0, 200.0)),
                    PathAnchor::corner(Point::new(250.0, 250.0)),
                    PathAnchor::corner(Point::new(200.0, 250.0)),
                ],
                true,
            ),
            GeomFillRule::NonZero,
        );
        let baked = rasterize_items_masked_rgba(&[item], &[far_mask], 2.0, 1024.0, &[]).unwrap();
        assert!(baked.is_none());
    }

    #[test]
    fn rasterizes_inner_and_outer_strokes_at_expected_positions() {
        let make_rect = |align: StrokeAlign| {
            let mut rect = VectorPath::rectangle(100.0, 60.0, 0.0);
            rect.fill = Some(duckx_core::Paint::TRANSPARENT);
            rect.stroke = duckx_core::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0));
            rect.stroke_width = 10.0;
            rect.stroke_align = align;
            RasterItem {
                transform: Transform2D::IDENTITY,
                kind: RasterItemKind::Path {
                    path: rect,
                    fallback_fill: Rgba::BLACK,
                },
            }
        };

        // Inner stroke stays inside 0..100 x 0..60 (minus 1px AA margin on bounds).
        let inner_out =
            rasterize_items(&[make_rect(StrokeAlign::Inner)], RasterFormat::Png, &[]).unwrap();
        let inner_img = image::load_from_memory(&inner_out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let sx = inner_out.pixel_width as f32 / inner_out.world_bounds.width();
        let sy = inner_out.pixel_height as f32 / inner_out.world_bounds.height();
        let sample = |img: &RgbaImage, out: &super::RasterOutput, wx: f32, wy: f32| {
            let sx = out.pixel_width as f32 / out.world_bounds.width();
            let sy = out.pixel_height as f32 / out.world_bounds.height();
            let px_x = ((wx - out.world_bounds.min.x) * sx).round() as u32;
            let px_y = ((wy - out.world_bounds.min.y) * sy).round() as u32;
            *img.get_pixel(
                px_x.min(out.pixel_width - 1),
                px_y.min(out.pixel_height - 1),
            )
        };
        let _ = (sx, sy);
        // At (50, 7) -> inside the 10px inner band -> strong red.
        assert!(sample(&inner_img, &inner_out, 50.0, 7.0)[0] > 200);
        // At (50, 30) -> center hole -> transparent.
        assert_eq!(sample(&inner_img, &inner_out, 50.0, 30.0)[3], 0);

        // Outer stroke expands bounds out to -10..110 x -10..70.
        let outer_out =
            rasterize_items(&[make_rect(StrokeAlign::Outer)], RasterFormat::Png, &[]).unwrap();
        assert!(outer_out.world_bounds.min.x <= -9.5);
        assert!(outer_out.world_bounds.max.x >= 109.5);
        let outer_img = image::load_from_memory(&outer_out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        // Outside band (50, -6) -> strong red; inside band (50, 6) -> transparent.
        assert!(sample(&outer_img, &outer_out, 50.0, -6.0)[0] > 200);
        assert_eq!(sample(&outer_img, &outer_out, 50.0, 6.0)[3], 0);
    }

    #[test]
    fn rasterizes_linear_and_radial_gradient_fills_and_guards_outer_stroke_fast_path() {
        let mut lin_rect = VectorPath::rectangle(100.0, 40.0, 0.0);
        lin_rect.fill = Some(CorePaint::Linear(duckx_core::LinearGradient::from_angle(
            90.0,
            vec![
                GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                GradientStop::new(0.5, Rgba::new(0.0, 1.0, 0.0, 1.0)),
                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        )));
        let lin_out = rasterize_items(
            &[RasterItem {
                transform: Transform2D::IDENTITY,
                kind: RasterItemKind::Path {
                    path: lin_rect,
                    fallback_fill: Rgba::BLACK,
                },
            }],
            RasterFormat::Png,
            &[],
        )
        .unwrap();
        let lin_img = image::load_from_memory(&lin_out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let left = lin_img.get_pixel(4, 40).0;
        let mid = lin_img.get_pixel(100, 40).0;
        let right = lin_img.get_pixel(195, 40).0;
        assert!(left[0] > 220 && left[2] < 30, "left={left:?}");
        assert!(mid[1] > 220 && mid[0] < 30 && mid[2] < 30, "mid={mid:?}");
        assert!(right[2] > 220 && right[0] < 30, "right={right:?}");

        // Transparent gradient fill with Outer stroke must NOT reveal hidden inner stroke half.
        let mut fade_rect = VectorPath::rectangle(100.0, 60.0, 0.0);
        fade_rect.fill = Some(CorePaint::Radial(duckx_core::RadialGradient::centered(
            vec![
                GradientStop::new(0.0, Rgba::new(0.0, 0.0, 1.0, 0.0)),
                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        )));
        fade_rect.stroke = CorePaint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0));
        fade_rect.stroke_width = 12.0;
        fade_rect.stroke_align = StrokeAlign::Outer;
        let fade_out = rasterize_items(
            &[RasterItem {
                transform: Transform2D::IDENTITY,
                kind: RasterItemKind::Path {
                    path: fade_rect,
                    fallback_fill: Rgba::BLACK,
                },
            }],
            RasterFormat::Png,
            &[],
        )
        .unwrap();
        let fade_img = image::load_from_memory(&fade_out.encoded_bytes)
            .unwrap()
            .to_rgba8();
        let sx = fade_out.pixel_width as f32 / fade_out.world_bounds.width();
        let sy = fade_out.pixel_height as f32 / fade_out.world_bounds.height();
        let sample = |wx: f32, wy: f32| {
            let px = ((wx - fade_out.world_bounds.min.x) * sx)
                .round()
                .clamp(0.0, (fade_out.pixel_width - 1) as f32) as u32;
            let py = ((wy - fade_out.world_bounds.min.y) * sy)
                .round()
                .clamp(0.0, (fade_out.pixel_height - 1) as f32) as u32;
            fade_img.get_pixel(px, py).0
        };
        // Just inside the edge (50, 4) would be red if the 2x fast path fired erroneously!
        let inside_edge = sample(50.0, 4.0);
        assert!(
            inside_edge[0] < 10 && inside_edge[2] > 100,
            "inner stroke leaked under transparent gradient fill: {inside_edge:?}"
        );
        // Outside edge (50, -6) must be red outer stroke.
        let outside_edge = sample(50.0, -6.0);
        assert!(outside_edge[0] > 200, "outer stroke missing: {outside_edge:?}");
    }

    #[test]
    fn rasterize_path_bgra_outputs_straight_bgra_and_bleeds_transparent_border() {
        let mut path = VectorPath::rectangle(40.0, 20.0, 0.0);
        path.fill = Some(CorePaint::Linear(duckx_core::LinearGradient::from_angle(
            90.0,
            vec![
                GradientStop::new(0.0, Rgba::new(1.0, 0.0, 0.0, 1.0)),
                GradientStop::new(1.0, Rgba::new(0.0, 0.0, 1.0, 1.0)),
            ],
        )));
        let bounds = Aabb {
            min: Vec2::new(-4.0, -4.0),
            max: Vec2::new(44.0, 24.0),
        };
        let bgra = rasterize_path_bgra(&path, Transform2D::IDENTITY, Rgba::BLACK, bounds, 48, 28)
            .expect("bgra");
        assert_eq!(bgra.len(), 48 * 28 * 4);
        // Interior left pixel (x=6, y=14) -> red in BGRA [B=low, G=low, R=high, A=255]
        let left_i = (14 * 48 + 6) * 4;
        assert!(bgra[left_i + 2] > 220 && bgra[left_i] < 40 && bgra[left_i + 3] == 255);
        // Interior right pixel (x=41, y=14) -> blue in BGRA [B=high, G=low, R=low, A=255]
        let right_i = (14 * 48 + 41) * 4;
        assert!(bgra[right_i] > 220 && bgra[right_i + 2] < 40 && bgra[right_i + 3] == 255);
        // Pixel immediately outside left edge (x=3, y=14) -> alpha=0, bled red RGB.
        let pad_i = (14 * 48 + 3) * 4;
        assert_eq!(bgra[pad_i + 3], 0);
        assert!(bgra[pad_i + 2] > 200);
    }

    #[test]
    fn rasterizes_conic_diamond_and_freeform_fills_and_strokes() {
        let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
        let green = Rgba::new(0.0, 1.0, 0.0, 1.0);
        let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);
        let bounds = Aabb {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(80.0, 80.0),
        };

        // Conic: red at right (0°), blue at left (180°).
        let mut conic_p = VectorPath::rectangle(80.0, 80.0, 0.0);
        conic_p.fill = Some(CorePaint::Conic(duckx_core::ConicGradient::centered(
            0.0,
            vec![
                GradientStop::new(0.0, red),
                GradientStop::new(0.5, blue),
                GradientStop::new(1.0, red),
            ],
        )));
        let cb = rasterize_path_bgra(&conic_p, Transform2D::IDENTITY, Rgba::BLACK, bounds, 80, 80)
            .unwrap();
        let right = ((40 * 80 + 75) * 4) as usize;
        let left = ((40 * 80 + 5) * 4) as usize;
        assert!(cb[right + 2] > 220 && cb[right] < 40, "conic right");
        assert!(cb[left] > 220 && cb[left + 2] < 40, "conic left");

        // Diamond: red at center, blue outside L1 radius.
        let mut diamond_p = VectorPath::rectangle(80.0, 80.0, 0.0);
        diamond_p.fill = Some(CorePaint::Diamond(duckx_core::DiamondGradient::centered(
            vec![GradientStop::new(0.0, red), GradientStop::new(1.0, blue)],
        )));
        let db = rasterize_path_bgra(&diamond_p, Transform2D::IDENTITY, Rgba::BLACK, bounds, 80, 80)
            .unwrap();
        let center = (40 * 80 + 40) * 4;
        let corner = (2 * 80 + 2) * 4;
        assert!(db[center + 2] > 220 && db[center] < 40, "diamond center");
        assert!(db[corner] > 220 && db[corner + 2] < 40, "diamond corner");

        // Freeform fill + Conic stroke.
        let mut ff_p = VectorPath::rectangle(80.0, 80.0, 0.0);
        ff_p.fill = Some(CorePaint::Freeform(duckx_core::FreeformGradient::new(vec![
            duckx_core::FreeformPoint::new(Vec2::new(0.15, 0.5), red),
            duckx_core::FreeformPoint::new(Vec2::new(0.85, 0.5), green),
        ])));
        ff_p.stroke = CorePaint::Conic(duckx_core::ConicGradient::centered(
            0.0,
            vec![
                GradientStop::new(0.0, blue),
                GradientStop::new(0.5, red),
                GradientStop::new(1.0, blue),
            ],
        ));
        ff_p.stroke_width = 6.0;
        let fb = rasterize_path_bgra(&ff_p, Transform2D::IDENTITY, Rgba::BLACK, bounds, 80, 80)
            .unwrap();
        let ff_l = (40 * 80 + 12) * 4;
        let ff_r = (40 * 80 + 68) * 4;
        assert!(fb[ff_l + 2] > 200 && fb[ff_l + 1] < 60, "freeform left");
        assert!(fb[ff_r + 1] > 200 && fb[ff_r + 2] < 60, "freeform right");
    }
}
