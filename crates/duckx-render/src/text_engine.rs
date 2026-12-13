//! Unified `cosmic-text 0.19` text shaping, font discovery, outline, and export rasterization engine.
//!
//! Font catalog discovery, PNG/JPEG export rasterization, and Create Outline vector conversion
//! share [`with_text_engine`] and [`build_text_buffer`].

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use cosmic_text::skrifa::{FontRef, MetadataProvider as _, Tag};
use cosmic_text::{
    Align, Attrs, Buffer, Color as CosmicColor, Family, FeatureTag, FontFeatures, FontSystem,
    Hinting, Metrics, Shaping, Style, SwashCache, SwashContent, Weight, Wrap, fontdb,
};
use duckx_core::{Rgba, Text, TextAlign, TextMeasurer, TextRunStyle, Vec2};

use crate::rasterize::RasterTextFont;

/// Metadata for an installed or bundled font family discovered by [`list_font_families`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamilyInfo {
    pub name: String,
    /// Available weights (`100..=900`, sorted ascending, deduplicated).
    pub weights: Vec<u16>,
    pub has_italic: bool,
    pub is_variable: bool,
}

struct TextEngineState {
    font_system: FontSystem,
    swash_cache: SwashCache,
    loaded_extra_fonts: bool,
    cached_families: Option<Vec<FontFamilyInfo>>,
}

static TEXT_ENGINE_STATE: OnceLock<Mutex<TextEngineState>> = OnceLock::new();

fn detect_locale() -> String {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .map(|s| s.split('.').next().unwrap_or("en-US").replace('_', "-"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en-US".to_string())
}

fn build_database(extra_fonts: &[RasterTextFont]) -> fontdb::Database {
    let mut db = fontdb::Database::new();
    // Load bundled fonts FIRST so e.g. bundled Google Sans static TTFs take priority
    // over a variable or older user-installed system font with the same family name.
    for font_bytes in extra_fonts {
        if !font_bytes.is_empty() {
            db.load_font_data(font_bytes.clone());
        }
    }
    db.load_system_fonts();
    db
}

/// Returns `true` once the process-wide `cosmic-text` font database has finished initializing.
pub fn is_text_engine_ready() -> bool {
    TEXT_ENGINE_STATE.get().is_some()
}

/// Eagerly initializes the process-wide `cosmic-text` font database so a background thread
/// can scan system fonts before the UI thread requests vector text outlines.
pub fn warm_up_text_engine(extra_fonts: &[RasterTextFont]) {
    let _ = with_text_engine(extra_fonts, |_, _| ());
}

/// Runs `f` with exclusive access to the process-wide `cosmic-text` `FontSystem` and `SwashCache`.
///
/// Any `extra_fonts` (such as bundled `Google Sans`) are loaded *before* system fonts so
/// bundled families take priority over user-installed system fonts.
pub fn with_text_engine<R>(
    extra_fonts: &[RasterTextFont],
    f: impl FnOnce(&mut FontSystem, &mut SwashCache) -> R,
) -> Result<R, String> {
    let lock = TEXT_ENGINE_STATE.get_or_init(|| {
        let has_extra = extra_fonts.iter().any(|b| !b.is_empty());
        let db = build_database(extra_fonts);
        Mutex::new(TextEngineState {
            font_system: FontSystem::new_with_locale_and_db(detect_locale(), db),
            swash_cache: SwashCache::new(),
            loaded_extra_fonts: has_extra,
            cached_families: None,
        })
    });
    let mut guard = lock
        .lock()
        .map_err(|_| "Text engine lock poisoned".to_string())?;
    let has_extra = extra_fonts.iter().any(|b| !b.is_empty());
    if !guard.loaded_extra_fonts && has_extra {
        let db = build_database(extra_fonts);
        guard.font_system = FontSystem::new_with_locale_and_db(detect_locale(), db);
        guard.swash_cache = SwashCache::new();
        guard.loaded_extra_fonts = true;
        guard.cached_families = None;
    }
    let state = &mut *guard;
    Ok(f(&mut state.font_system, &mut state.swash_cache))
}

/// Lists all available font families (bundled + OS installed) sorted alphabetically.
pub fn list_font_families(extra_fonts: &[RasterTextFont]) -> Result<Vec<FontFamilyInfo>, String> {
    let lock = TEXT_ENGINE_STATE.get_or_init(|| {
        let has_extra = extra_fonts.iter().any(|b| !b.is_empty());
        let db = build_database(extra_fonts);
        Mutex::new(TextEngineState {
            font_system: FontSystem::new_with_locale_and_db(detect_locale(), db),
            swash_cache: SwashCache::new(),
            loaded_extra_fonts: has_extra,
            cached_families: None,
        })
    });
    let mut guard = lock
        .lock()
        .map_err(|_| "Text engine lock poisoned".to_string())?;
    let has_extra = extra_fonts.iter().any(|b| !b.is_empty());
    if !guard.loaded_extra_fonts && has_extra {
        let db = build_database(extra_fonts);
        guard.font_system = FontSystem::new_with_locale_and_db(detect_locale(), db);
        guard.swash_cache = SwashCache::new();
        guard.loaded_extra_fonts = true;
        guard.cached_families = None;
    }
    if let Some(cached) = &guard.cached_families {
        return Ok(cached.clone());
    }

    #[derive(Default)]
    struct FamilyAccum {
        display_name: String,
        weights: Vec<u16>,
        has_italic: bool,
        is_variable: bool,
    }

    let mut by_key: BTreeMap<String, FamilyAccum> = BTreeMap::new();
    let wght_tag = Tag::new(b"wght");
    let db = guard.font_system.db();
    for face in db.faces() {
        let Some(family_name) = face
            .families
            .iter()
            .find(|(_, lang)| *lang == fontdb::Language::English_UnitedStates)
            .or_else(|| face.families.first())
            .map(|(name, _)| name.trim())
            .filter(|name| !name.is_empty() && !name.starts_with('@'))
        else {
            continue;
        };

        let key = family_name.to_ascii_lowercase();
        let entry = by_key.entry(key).or_insert_with(|| FamilyAccum {
            display_name: family_name.to_string(),
            ..Default::default()
        });

        let w = face.weight.0.clamp(100, 900);
        entry.weights.push(w);
        if matches!(face.style, fontdb::Style::Italic | fontdb::Style::Oblique) {
            entry.has_italic = true;
        }

        let var_range = db.with_face_data(face.id, |data, face_index| {
            let font = FontRef::from_index(data, face_index).ok()?;
            let axis = font.axes().iter().find(|a| a.tag() == wght_tag)?;
            Some((axis.min_value(), axis.max_value()))
        });
        if let Some(Some((min_w, max_w))) = var_range {
            entry.is_variable = true;
            for stop in [100u16, 200, 300, 400, 500, 600, 700, 800, 900] {
                let sf = f32::from(stop);
                if sf >= min_w - 0.5 && sf <= max_w + 0.5 {
                    entry.weights.push(stop);
                }
            }
        }
    }

    let mut list: Vec<FontFamilyInfo> = by_key
        .into_values()
        .map(|mut acc| {
            acc.weights.sort_unstable();
            acc.weights.dedup();
            if acc.weights.is_empty() {
                acc.weights.push(400);
            }
            FontFamilyInfo {
                name: acc.display_name,
                weights: acc.weights,
                has_italic: acc.has_italic,
                is_variable: acc.is_variable,
            }
        })
        .collect();
    list.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    guard.cached_families = Some(list.clone());
    Ok(list)
}

#[inline]
pub(crate) fn rgba_to_u8(c: Rgba) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[inline]
pub(crate) fn to_cosmic_color(c: Rgba) -> CosmicColor {
    let [r, g, b, a] = rgba_to_u8(c);
    CosmicColor::rgba(r, g, b, a)
}

#[inline]
pub(crate) fn from_cosmic_color(c: CosmicColor) -> [u8; 4] {
    [c.r(), c.g(), c.b(), c.a()]
}

#[inline]
pub(crate) fn premul_rgba_to_straight_rgba(premul: &[u8]) -> Vec<u8> {
    let mut straight = Vec::with_capacity(premul.len());
    for px in premul.chunks_exact(4) {
        let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
        if a == 0 {
            straight.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            straight.extend_from_slice(&[r, g, b, 255]);
        } else {
            let a16 = a as u16;
            let half = a16 / 2;
            let ur = (((r as u16 * 255) + half) / a16).min(255) as u8;
            let ug = (((g as u16 * 255) + half) / a16).min(255) as u8;
            let ub = (((b as u16 * 255) + half) / a16).min(255) as u8;
            straight.extend_from_slice(&[ur, ug, ub, a]);
        }
    }
    straight
}

#[inline]
fn blend_premul_pixel_slice(buf: &mut [u8], width: u32, x: u32, y: u32, straight_rgba: [u8; 4]) {
    let sa = straight_rgba[3] as u16;
    if sa == 0 {
        return;
    }
    let sr = (straight_rgba[0] as u16 * sa + 127) / 255;
    let sg = (straight_rgba[1] as u16 * sa + 127) / 255;
    let sb = (straight_rgba[2] as u16 * sa + 127) / 255;
    let idx = ((y as usize * width as usize + x as usize) * 4) as usize;
    let Some(dst) = buf.get_mut(idx..idx + 4) else {
        return;
    };
    if sa == 255 {
        dst[0] = sr as u8;
        dst[1] = sg as u8;
        dst[2] = sb as u8;
        dst[3] = 255;
    } else {
        let inv = 255 - sa;
        dst[0] = (sr + (dst[0] as u16 * inv + 127) / 255).min(255) as u8;
        dst[1] = (sg + (dst[1] as u16 * inv + 127) / 255).min(255) as u8;
        dst[2] = (sb + (dst[2] as u16 * inv + 127) / 255).min(255) as u8;
        dst[3] = (sa + (dst[3] as u16 * inv + 127) / 255).min(255) as u8;
    }
}

#[inline]
pub(crate) fn fill_premul_rect_clipped(
    buf: &mut [u8],
    width: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    straight_rgba: [u8; 4],
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
) {
    if w <= 0.0 || h <= 0.0 || straight_rgba[3] == 0 {
        return;
    }
    let rx0 = (x.floor() as i32).max(clip_x0);
    let ry0 = (y.floor() as i32).max(clip_y0);
    let rx1 = ((x + w).ceil() as i32).min(clip_x1);
    let ry1 = ((y + h).ceil() as i32).min(clip_y1);
    for py in ry0..ry1 {
        for px in rx0..rx1 {
            blend_premul_pixel_slice(buf, width, px as u32, py as u32, straight_rgba);
        }
    }
}

/// Resolves `text.font_family` with fallback to `default_font_family`.
pub fn resolve_font_family<'a>(text: &'a Text, default_font_family: &'a str) -> &'a str {
    text.font_family
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(default_font_family)
}

/// Converts [`TextAlign`] to `cosmic-text` [`Align`].
pub fn align_to_cosmic(align: TextAlign) -> Align {
    match align {
        TextAlign::Left => Align::Left,
        TextAlign::Center => Align::Center,
        TextAlign::Right => Align::Right,
        TextAlign::Justify => Align::Justified,
    }
}

fn make_attrs<'a>(
    family_name: &'a str,
    color: Rgba,
    weight: f32,
    italic: bool,
    letter_spacing_px: f32,
    font_size_px: f32,
    kerning: bool,
    metadata: usize,
) -> Attrs<'a> {
    let mut features = FontFeatures::new();
    if kerning {
        features.enable(FeatureTag::KERNING);
    } else {
        features.disable(FeatureTag::KERNING);
    }
    let ls_em = if font_size_px > 0.0 {
        letter_spacing_px / font_size_px
    } else {
        0.0
    };
    Attrs::new()
        .family(Family::Name(family_name))
        .color(to_cosmic_color(color))
        .weight(Weight(weight.round().clamp(100.0, 900.0) as u16))
        .style(if italic { Style::Italic } else { Style::Normal })
        .letter_spacing(ls_em)
        .font_features(features)
        .metadata(metadata)
}

/// Shapes a [`Text`] object in world coordinates (`scale = 1.0`) with hinting disabled
/// so canvas rasterization, outlines, export rasterization, and inline edit match 1:1.
pub fn build_text_buffer(
    font_system: &mut FontSystem,
    text: &Text,
    default_font_family: &str,
) -> Buffer {
    let font_size = text.font_size.max(1.0);
    let line_height = text.line_height.max(1.0);
    let pad_x = text.padding.max(0.0);
    let wrap_w = (text.width - pad_x * 2.0).max(1.0);
    let family_name = resolve_font_family(text, default_font_family);
    let align = align_to_cosmic(text.align);

    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_hinting(Hinting::Disabled);
    buffer.set_size(Some(wrap_w), None);
    buffer.set_wrap(Wrap::WordOrGlyph);

    let default_attrs = make_attrs(
        family_name,
        text.color,
        text.weight,
        text.italic,
        text.letter_spacing,
        font_size,
        text.kerning,
        0,
    );

    if text.content.is_empty() {
        buffer.set_rich_text(
            [("", default_attrs.clone())],
            &default_attrs,
            Shaping::Advanced,
            Some(align),
        );
    } else {
        let runs = text.resolved_runs();
        let spans: Vec<(&str, Attrs<'_>)> = runs
            .iter()
            .enumerate()
            .filter_map(|(idx, run)| {
                let slice = text.content.get(run.start..run.end)?;
                let attrs = make_attrs(
                    family_name,
                    run.color,
                    run.weight,
                    run.italic,
                    text.letter_spacing,
                    font_size,
                    text.kerning,
                    idx,
                );
                Some((slice, attrs))
            })
            .collect();
        buffer.set_rich_text(spans, &default_attrs, Shaping::Advanced, Some(align));
    }

    buffer.shape_until_scroll(font_system, false);
    buffer
}

/// Rasterizes a swash glyph image into a premultiplied RGBA buffer clipped to `clip_*`.
pub(crate) fn blend_swash_glyph(
    buf: &mut [u8],
    buf_w: u32,
    img: &cosmic_text::SwashImage,
    gx: i32,
    gy: i32,
    base_color: [u8; 4],
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
) {
    let gw = img.placement.width as i32;
    let gh = img.placement.height as i32;
    if gw <= 0 || gh <= 0 {
        return;
    }

    match img.content {
        SwashContent::Mask => {
            let [cr, cg, cb, ca] = base_color;
            if ca == 0 {
                return;
            }
            for py in 0..gh {
                let dy = gy + py;
                if dy < clip_y0 || dy >= clip_y1 {
                    continue;
                }
                for px in 0..gw {
                    let dx = gx + px;
                    if dx < clip_x0 || dx >= clip_x1 {
                        continue;
                    }
                    let mask_a = img.data[(py * gw + px) as usize] as u16;
                    if mask_a == 0 {
                        continue;
                    }
                    let alpha = (mask_a * ca as u16 + 127) / 255;
                    if alpha == 0 {
                        continue;
                    }
                    blend_premul_pixel_slice(
                        buf,
                        buf_w,
                        dx as u32,
                        dy as u32,
                        [cr, cg, cb, alpha as u8],
                    );
                }
            }
        }
        SwashContent::Color => {
            let opacity = base_color[3] as u16;
            if opacity == 0 {
                return;
            }
            for py in 0..gh {
                let dy = gy + py;
                if dy < clip_y0 || dy >= clip_y1 {
                    continue;
                }
                for px in 0..gw {
                    let dx = gx + px;
                    if dx < clip_x0 || dx >= clip_x1 {
                        continue;
                    }
                    let src_idx = ((py * gw + px) * 4) as usize;
                    let r = img.data[src_idx];
                    let g = img.data[src_idx + 1];
                    let b = img.data[src_idx + 2];
                    let a = ((img.data[src_idx + 3] as u16 * opacity + 127) / 255) as u8;
                    if a == 0 {
                        continue;
                    }
                    blend_premul_pixel_slice(buf, buf_w, dx as u32, dy as u32, [r, g, b, a]);
                }
            }
        }
        SwashContent::SubpixelMask => {
            let [cr, cg, cb, ca] = base_color;
            if ca == 0 {
                return;
            }
            for py in 0..gh {
                let dy = gy + py;
                if dy < clip_y0 || dy >= clip_y1 {
                    continue;
                }
                for px in 0..gw {
                    let dx = gx + px;
                    if dx < clip_x0 || dx >= clip_x1 {
                        continue;
                    }
                    let src_idx = ((py * gw + px) * 3) as usize;
                    let mask_a = ((img.data[src_idx] as u16
                        + img.data[src_idx + 1] as u16
                        + img.data[src_idx + 2] as u16
                        + 1)
                        / 3) as u16;
                    if mask_a == 0 {
                        continue;
                    }
                    let alpha = (mask_a * ca as u16 + 127) / 255;
                    if alpha == 0 {
                        continue;
                    }
                    blend_premul_pixel_slice(
                        buf,
                        buf_w,
                        dx as u32,
                        dy as u32,
                        [cr, cg, cb, alpha as u8],
                    );
                }
            }
        }
    }
}

/// Measures the widest unwrapped line of `content` under `cosmic-text` unhinted shaping.
#[allow(clippy::too_many_arguments)]
pub fn measure_text_max_line_width(
    content: &str,
    font_family: Option<&str>,
    font_size: f32,
    weight: f32,
    italic: bool,
    letter_spacing: f32,
    kerning: bool,
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> f32 {
    measure_rich_text_max_line_width(
        content,
        font_family,
        font_size,
        weight,
        italic,
        letter_spacing,
        kerning,
        &[],
        default_font_family,
        extra_fonts,
    )
}

/// Measures the widest unwrapped line of `content` with per-span weight/italic overrides.
#[allow(clippy::too_many_arguments)]
pub fn measure_rich_text_max_line_width(
    content: &str,
    font_family: Option<&str>,
    font_size: f32,
    weight: f32,
    italic: bool,
    letter_spacing: f32,
    kerning: bool,
    runs: &[duckx_core::TextRunStyle],
    default_font_family: &str,
    extra_fonts: &[RasterTextFont],
) -> f32 {
    if content.is_empty() || font_size <= 0.0 {
        return 0.0;
    }
    let font_size = font_size.max(1.0);
    let line_height = (font_size * 1.35).max(1.0);
    let family = font_family
        .filter(|name| !name.is_empty())
        .unwrap_or(default_font_family);

    with_text_engine(extra_fonts, |font_system, _| {
        let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
        buffer.set_hinting(Hinting::Disabled);
        buffer.set_size(None, None);
        buffer.set_wrap(Wrap::None);
        let default_attrs = make_attrs(
            family,
            Rgba::BLACK,
            weight,
            italic,
            letter_spacing,
            font_size,
            kerning,
            0,
        );
        if runs.is_empty() {
            buffer.set_text(content, &default_attrs, Shaping::Advanced, None);
        } else {
            let spans: Vec<(&str, Attrs<'_>)> = runs
                .iter()
                .enumerate()
                .filter_map(|(idx, run)| {
                    let slice = content.get(run.start..run.end)?;
                    let attrs = make_attrs(
                        family,
                        Rgba::BLACK,
                        run.weight,
                        run.italic,
                        letter_spacing,
                        font_size,
                        kerning,
                        idx,
                    );
                    Some((slice, attrs))
                })
                .collect();
            buffer.set_rich_text(spans, &default_attrs, Shaping::Advanced, None);
        }
        buffer.shape_until_scroll(font_system, false);
        buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0f32, f32::max)
    })
    .unwrap_or(0.0)
}

/// Headless [`duckx_core::TextMeasurer`] backed by `cosmic-text` so CLI/scripts
/// measure Bookmark, Text, and AsciiArtboard dimensions identically to the text engine.
#[derive(Clone, Debug)]
pub struct CosmicTextMeasurer {
    default_font_family: String,
    extra_fonts: Vec<RasterTextFont>,
}

impl Default for CosmicTextMeasurer {
    fn default() -> Self {
        Self {
            default_font_family: "Google Sans".to_string(),
            extra_fonts: Vec::new(),
        }
    }
}

impl CosmicTextMeasurer {
    pub fn new(default_font_family: impl Into<String>, extra_fonts: Vec<RasterTextFont>) -> Self {
        let family = default_font_family.into();
        Self {
            default_font_family: if family.trim().is_empty() {
                "Google Sans".to_string()
            } else {
                family
            },
            extra_fonts,
        }
    }
}

impl TextMeasurer for CosmicTextMeasurer {
    fn measure_bookmark_max_line_width(&mut self, font_size: f32, text: &str) -> f32 {
        measure_text_max_line_width(
            text,
            Some(&self.default_font_family),
            font_size,
            600.0,
            false,
            0.0,
            true,
            &self.default_font_family,
            &self.extra_fonts,
        )
    }

    fn measure_text_max_line_width(
        &mut self,
        font_size: f32,
        font_family: Option<&str>,
        weight: f32,
        italic: bool,
        letter_spacing: f32,
        kerning: bool,
        text: &str,
        runs: &[TextRunStyle],
    ) -> f32 {
        measure_rich_text_max_line_width(
            text,
            font_family,
            font_size,
            weight,
            italic,
            letter_spacing,
            kerning,
            runs,
            &self.default_font_family,
            &self.extra_fonts,
        )
    }

    fn measure_monospace_cell(&mut self, font_size: f32) -> Vec2 {
        let font_size = font_size.max(1.0);
        let line_height = (font_size * 1.35).max(1.0);
        let width = with_text_engine(&self.extra_fonts, |font_system, _| {
            let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
            buffer.set_hinting(Hinting::Disabled);
            buffer.set_size(None, None);
            buffer.set_wrap(Wrap::None);
            let attrs = Attrs::new().family(Family::Monospace);
            buffer.set_text("M", &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);
            buffer
                .layout_runs()
                .map(|run| run.line_w)
                .fold(0.0f32, f32::max)
        })
        .unwrap_or(0.0);
        Vec2::new(width.max(font_size * 0.55), line_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn bundled_google_sans() -> Vec<RasterTextFont> {
        let font_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .join("assets/fonts/Google_Sans");
        let mut out = Vec::new();
        for name in [
            "GoogleSans-Regular.ttf",
            "GoogleSans-Medium.ttf",
            "GoogleSans-SemiBold.ttf",
            "GoogleSans-Bold.ttf",
            "GoogleSans-Italic.ttf",
            "GoogleSans-MediumItalic.ttf",
            "GoogleSans-SemiBoldItalic.ttf",
            "GoogleSans-BoldItalic.ttf",
        ] {
            let path = font_dir.join(name);
            if let Ok(bytes) = std::fs::read(&path) {
                out.push(bytes);
            }
        }
        out
    }

    #[test]
    fn bundled_fonts_are_prioritized_and_catalog_lists_weights() {
        let fonts = bundled_google_sans();
        let list = list_font_families(&fonts).expect("font catalog");
        let gs = list
            .iter()
            .find(|f| f.name == "Google Sans")
            .expect("Google Sans in font catalog");
        assert!(gs.weights.contains(&400));
        assert!(gs.weights.contains(&700));
        assert!(gs.has_italic);
        assert!(list.iter().all(|f| !f.name.starts_with('@')));
    }

    #[test]
    fn kerning_and_letter_spacing_affect_measured_width() {
        let fonts = bundled_google_sans();
        let kern_on = measure_text_max_line_width(
            "AVATAR",
            Some("Google Sans"),
            72.0,
            700.0,
            false,
            0.0,
            true,
            "Google Sans",
            &fonts,
        );
        let kern_off = measure_text_max_line_width(
            "AVATAR",
            Some("Google Sans"),
            72.0,
            700.0,
            false,
            0.0,
            false,
            "Google Sans",
            &fonts,
        );
        assert!(
            kern_on < kern_off - 1.0,
            "expected kerning on ({kern_on}) < off ({kern_off})"
        );

        let spaced = measure_text_max_line_width(
            "AVATAR",
            Some("Google Sans"),
            72.0,
            700.0,
            false,
            10.0,
            true,
            "Google Sans",
            &fonts,
        );
        assert!(
            spaced > kern_on + 40.0,
            "expected tracking growth: {spaced}"
        );
    }

    #[test]
    fn cosmic_text_measurer_measures_bookmark_text_and_ascii_cells() {
        let fonts = bundled_google_sans();
        let mut measurer = CosmicTextMeasurer::new("Google Sans", fonts);
        let bm_w = measurer.measure_bookmark_max_line_width(14.0, "Hello World");
        assert!(bm_w > 20.0);
        let text_w = measurer.measure_text_max_line_width(
            16.0,
            Some("Google Sans"),
            400.0,
            false,
            0.0,
            true,
            "Line 1\nMuch Longer Line 2",
            &[],
        );
        assert!(text_w > bm_w * 0.5);
        let cell = measurer.measure_monospace_cell(14.0);
        assert!(cell.x >= 14.0 * 0.55);
        assert!(cell.y >= 14.0);

        let mut session = duckx_core::Session::new(Vec2::new(800.0, 600.0));
        let _ = session.exec(duckx_core::AddObject {
            name: "Ascii".into(),
            object: duckx_core::NewObject::AsciiArtboard(duckx_core::AsciiArtboard::new()),
            transform: duckx_core::Transform2D::IDENTITY,
            parent: None,
        });
        assert_eq!(session.sync_all_ascii_metrics(&mut measurer), 1);
    }
}
