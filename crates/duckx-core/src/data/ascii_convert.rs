//! Image-to-ASCII conversion, BIG text banners, and AsciiUI-inspired component stamps.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::data::ascii_artboard::{AsciiArtboard, AsciiBoxStyle, stamp_template_styled};

/// Character ramp / rendering mode for image-to-ASCII conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiCharsetKind {
    #[default]
    Standard,
    Detailed,
    Blocks,
    Minimal,
    Binary,
    Dots,
    Braille,
    Edge,
    Custom,
}

impl AsciiCharsetKind {
    pub const ALL: [Self; 9] = [
        Self::Standard,
        Self::Detailed,
        Self::Blocks,
        Self::Minimal,
        Self::Binary,
        Self::Dots,
        Self::Braille,
        Self::Edge,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Detailed => "Detailed",
            Self::Blocks => "Blocks",
            Self::Minimal => "Minimal",
            Self::Binary => "Binary",
            Self::Dots => "Dots",
            Self::Braille => "Braille",
            Self::Edge => "Edge",
            Self::Custom => "Custom",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Detailed => "detailed",
            Self::Blocks => "blocks",
            Self::Minimal => "minimal",
            Self::Binary => "binary",
            Self::Dots => "dots",
            Self::Braille => "braille",
            Self::Edge => "edge",
            Self::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "detailed" => Self::Detailed,
            "blocks" | "block" => Self::Blocks,
            "minimal" => Self::Minimal,
            "binary" => Self::Binary,
            "dots" | "dot" => Self::Dots,
            "braille" => Self::Braille,
            "edge" | "edges" | "outline" => Self::Edge,
            "custom" => Self::Custom,
            _ => Self::Standard,
        }
    }

    pub fn ramp(self) -> &'static str {
        match self {
            Self::Standard => " .:-=+*#%@",
            Self::Detailed => {
                " .'`^\",:;Il!i><~+_-?][}{1)(|\\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$"
            }
            Self::Blocks => " ░▒▓█",
            Self::Minimal => " .:+*#",
            Self::Binary => " 01",
            Self::Dots => " .·:•●",
            Self::Braille | Self::Edge | Self::Custom => " .:-=+*#%@",
        }
    }
}

/// Dithering algorithm applied during image-to-ASCII conversion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiDither {
    #[default]
    None,
    Bayer4x4,
    FloydSteinberg,
}

impl AsciiDither {
    pub const ALL: [Self; 3] = [Self::None, Self::Bayer4x4, Self::FloydSteinberg];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Bayer4x4 => "Bayer",
            Self::FloydSteinberg => "Floyd–Steinberg",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bayer4x4 => "bayer4x4",
            Self::FloydSteinberg => "floyd_steinberg",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "bayer" | "bayer4x4" | "ordered" => Self::Bayer4x4,
            "floyd" | "floyd_steinberg" | "fs" | "error_diffusion" => Self::FloydSteinberg,
            _ => Self::None,
        }
    }
}

/// Options controlling image-to-ASCII conversion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AsciiImageOptions {
    #[serde(default)]
    pub charset: AsciiCharsetKind,
    #[serde(default)]
    pub custom_chars: String,
    #[serde(default)]
    pub dither: AsciiDither,
    #[serde(default = "default_ascii_img_width")]
    pub width: usize,
    #[serde(default)]
    pub height: Option<usize>,
    #[serde(default)]
    pub brightness: f32,
    #[serde(default)]
    pub contrast: f32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "default_ascii_threshold")]
    pub threshold: f32,
    #[serde(default = "default_cell_aspect")]
    pub cell_aspect: f32,
    #[serde(default = "default_true")]
    pub resize_board: bool,
}

fn default_ascii_img_width() -> usize {
    64
}

fn default_ascii_threshold() -> f32 {
    0.5
}

fn default_cell_aspect() -> f32 {
    AsciiArtboard::DEFAULT_CELL_W / AsciiArtboard::DEFAULT_CELL_H
}

fn default_true() -> bool {
    true
}

impl Default for AsciiImageOptions {
    fn default() -> Self {
        Self {
            charset: AsciiCharsetKind::Standard,
            custom_chars: String::new(),
            dither: AsciiDither::None,
            width: default_ascii_img_width(),
            height: None,
            brightness: 0.0,
            contrast: 0.0,
            invert: false,
            threshold: default_ascii_threshold(),
            cell_aspect: default_cell_aspect(),
            resize_board: true,
        }
    }
}

/// Computes target `(grid_w, grid_h)` preserving image aspect ratio compensated for monospace cells.
pub fn compute_ascii_image_dims(img_w: u32, img_h: u32, opts: &AsciiImageOptions) -> (usize, usize) {
    let out_w = opts.width.clamp(4, AsciiArtboard::MAX_GRID_DIM);
    if let Some(h) = opts.height {
        return (out_w, h.clamp(3, AsciiArtboard::MAX_GRID_DIM));
    }
    let aspect = opts.cell_aspect.clamp(0.2, 2.0);
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;
    let out_h = ((ih / iw) * out_w as f32 * aspect)
        .round()
        .clamp(3.0, AsciiArtboard::MAX_GRID_DIM as f32) as usize;
    (out_w, out_h)
}

fn bayer4(x: usize, y: usize) -> f32 {
    const M: [[u8; 4]; 4] = [
        [0, 8, 2, 10],
        [12, 4, 14, 6],
        [3, 11, 1, 9],
        [15, 7, 13, 5],
    ];
    (M[y & 3][x & 3] as f32 + 0.5) / 16.0
}

fn pixel_density(px: &image::Rgba<u8>, opts: &AsciiImageOptions, contrast_factor: f32) -> f32 {
    let a = px[3] as f32 / 255.0;
    let bg = if opts.invert { 0.0 } else { 255.0 };
    let r = (px[0] as f32 * a + bg * (1.0 - a)) / 255.0;
    let g = (px[1] as f32 * a + bg * (1.0 - a)) / 255.0;
    let b = (px[2] as f32 * a + bg * (1.0 - a)) / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let adjusted = ((luma - 0.5) * contrast_factor + 0.5 + opts.brightness.clamp(-1.0, 1.0))
        .clamp(0.0, 1.0);
    if opts.invert {
        adjusted
    } else {
        1.0 - adjusted
    }
}

fn sample_density_grid(img: &image::RgbaImage, opts: &AsciiImageOptions) -> Vec<f32> {
    let factor = 2.0_f32.powf(opts.contrast.clamp(-1.0, 1.0) * 2.5);
    img.pixels()
        .map(|p| pixel_density(p, opts, factor))
        .collect()
}

fn apply_binary_dither(grid: &mut [f32], w: usize, h: usize, threshold: f32, dither: AsciiDither) {
    match dither {
        AsciiDither::None => {
            for v in grid.iter_mut() {
                *v = if *v >= threshold { 1.0 } else { 0.0 };
            }
        }
        AsciiDither::Bayer4x4 => {
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let t = (threshold + (bayer4(x, y) - 0.5) * 0.65).clamp(0.0, 1.0);
                    grid[i] = if grid[i] >= t { 1.0 } else { 0.0 };
                }
            }
        }
        AsciiDither::FloydSteinberg => {
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let old = grid[i].clamp(0.0, 1.0);
                    let next = if old >= threshold { 1.0 } else { 0.0 };
                    let err = old - next;
                    grid[i] = next;
                    if x + 1 < w {
                        grid[i + 1] += err * (7.0 / 16.0);
                    }
                    if y + 1 < h {
                        if x > 0 {
                            grid[(y + 1) * w + (x - 1)] += err * (3.0 / 16.0);
                        }
                        grid[(y + 1) * w + x] += err * (5.0 / 16.0);
                        if x + 1 < w {
                            grid[(y + 1) * w + (x + 1)] += err * (1.0 / 16.0);
                        }
                    }
                }
            }
        }
    }
}

/// Max working-proxy edge length for interactive Image-to-ASCII preview.
pub const ASCII_PROXY_MAX_EDGE: u32 = 512;

/// Fast `O(dst_w * dst_h)` stratified area sampler for RGBA images.
///
/// Averages a 2×2 tap grid inside each output pixel's source footprint when
/// downscaling, falling back to a single pixel-centered tap when upscaling.
fn fast_sample_rgba(src: &image::RgbaImage, dst_w: u32, dst_h: u32) -> image::RgbaImage {
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    if sw == dw && sh == dh {
        return src.clone();
    }
    let src_buf = src.as_raw();
    let mut dst_buf = vec![0u8; (dw as usize) * (dh as usize) * 4];
    let sx_scale = sw as f32 / dw as f32;
    let sy_scale = sh as f32 / dh as f32;
    let tap_x = sx_scale > 1.0;
    let tap_y = sy_scale > 1.0;
    let sw_i = sw as usize;
    let max_x = sw - 1;
    let max_y = sh - 1;

    for dy in 0..dh {
        let fy0 = dy as f32 * sy_scale;
        let fy1 = (dy + 1) as f32 * sy_scale;
        let y_samples: [u32; 2] = if tap_y {
            [
                (fy0 + (fy1 - fy0) * 0.25).floor().clamp(0.0, max_y as f32) as u32,
                (fy0 + (fy1 - fy0) * 0.75).floor().clamp(0.0, max_y as f32) as u32,
            ]
        } else {
            let cy = ((dy as f32 + 0.5) * sy_scale).floor().clamp(0.0, max_y as f32) as u32;
            [cy, cy]
        };
        let row_out = (dy as usize) * (dw as usize) * 4;
        for dx in 0..dw {
            let fx0 = dx as f32 * sx_scale;
            let fx1 = (dx + 1) as f32 * sx_scale;
            let x_samples: [u32; 2] = if tap_x {
                [
                    (fx0 + (fx1 - fx0) * 0.25).floor().clamp(0.0, max_x as f32) as u32,
                    (fx0 + (fx1 - fx0) * 0.75).floor().clamp(0.0, max_x as f32) as u32,
                ]
            } else {
                let cx = ((dx as f32 + 0.5) * sx_scale).floor().clamp(0.0, max_x as f32) as u32;
                [cx, cx]
            };
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for &sy in &y_samples {
                let r_off = (sy as usize) * sw_i;
                for &sx in &x_samples {
                    let i = (r_off + sx as usize) * 4;
                    r += src_buf[i] as u32;
                    g += src_buf[i + 1] as u32;
                    b += src_buf[i + 2] as u32;
                    a += src_buf[i + 3] as u32;
                }
            }
            let out_i = row_out + (dx as usize) * 4;
            dst_buf[out_i] = ((r + 2) / 4) as u8;
            dst_buf[out_i + 1] = ((g + 2) / 4) as u8;
            dst_buf[out_i + 2] = ((b + 2) / 4) as u8;
            dst_buf[out_i + 3] = ((a + 2) / 4) as u8;
        }
    }
    image::RgbaImage::from_raw(dw, dh, dst_buf).unwrap()
}

/// Downscales `img` once to a working proxy whose longest edge is at most `512px`.
pub fn prepare_ascii_proxy_image(img: &image::RgbaImage) -> image::RgbaImage {
    let w = img.width().max(1);
    let h = img.height().max(1);
    let max_edge = w.max(h);
    if max_edge <= ASCII_PROXY_MAX_EDGE {
        return img.clone();
    }
    let scale = ASCII_PROXY_MAX_EDGE as f32 / max_edge as f32;
    let dw = (w as f32 * scale).round().max(1.0) as u32;
    let dh = (h as f32 * scale).round().max(1.0) as u32;
    fast_sample_rgba(img, dw, dh)
}

/// Converts an RGBA image into a flat `(grid_w, grid_h, cells)` ASCII grid.
pub fn rgba_image_to_ascii_grid(
    img: &image::RgbaImage,
    opts: &AsciiImageOptions,
) -> (usize, usize, Vec<char>) {
    let mut cache = None;
    rgba_image_to_ascii_grid_cached(img, opts, &mut cache)
}

/// Converts an RGBA image into ASCII while reusing a cached resampled buffer keyed on `(sw, sh)`.
pub fn rgba_image_to_ascii_grid_cached(
    img: &image::RgbaImage,
    opts: &AsciiImageOptions,
    cache: &mut Option<(u32, u32, image::RgbaImage)>,
) -> (usize, usize, Vec<char>) {
    let (out_w, out_h) = compute_ascii_image_dims(img.width(), img.height(), opts);
    let (sw, sh) = if opts.charset == AsciiCharsetKind::Braille {
        ((out_w * 2) as u32, (out_h * 4) as u32)
    } else {
        (out_w as u32, out_h as u32)
    };
    let need_resize = !matches!(cache.as_ref(), Some((cw, ch, _)) if *cw == sw && *ch == sh);
    if need_resize {
        *cache = Some((sw, sh, fast_sample_rgba(img, sw, sh)));
    }
    let resized = &cache.as_ref().unwrap().2;
    match opts.charset {
        AsciiCharsetKind::Braille => {
            let mut grid = sample_density_grid(resized, opts);
            let threshold = opts.threshold.clamp(0.0, 1.0);
            apply_binary_dither(&mut grid, sw as usize, sh as usize, threshold, opts.dither);
            let mut cells = vec![' '; out_w * out_h];
            for cy in 0..out_h {
                for cx in 0..out_w {
                    let bx = cx * 2;
                    let by = cy * 4;
                    let mut mask: u32 = 0;
                    let bits = [
                        (0, 0, 0x01),
                        (0, 1, 0x02),
                        (0, 2, 0x04),
                        (0, 3, 0x40),
                        (1, 0, 0x08),
                        (1, 1, 0x10),
                        (1, 2, 0x20),
                        (1, 3, 0x80),
                    ];
                    for (dx, dy, bit) in bits {
                        let idx = (by + dy) * sw as usize + (bx + dx);
                        if grid[idx] > 0.5 {
                            mask |= bit;
                        }
                    }
                    cells[cy * out_w + cx] = if mask == 0 {
                        ' '
                    } else {
                        char::from_u32(0x2800 + mask).unwrap_or(' ')
                    };
                }
            }
            (out_w, out_h, cells)
        }
        AsciiCharsetKind::Edge => {
            let grid = sample_density_grid(resized, opts);
            let thr = opts.threshold.clamp(0.05, 0.95) * 1.4;
            let mut cells = vec![' '; out_w * out_h];
            let at = |x: isize, y: isize| -> f32 {
                let cx = x.clamp(0, out_w as isize - 1) as usize;
                let cy = y.clamp(0, out_h as isize - 1) as usize;
                grid[cy * out_w + cx]
            };
            for y in 0..out_h {
                for x in 0..out_w {
                    let ix = x as isize;
                    let iy = y as isize;
                    let gx = -at(ix - 1, iy - 1) + at(ix + 1, iy - 1)
                        - 2.0 * at(ix - 1, iy)
                        + 2.0 * at(ix + 1, iy)
                        - at(ix - 1, iy + 1)
                        + at(ix + 1, iy + 1);
                    let gy = -at(ix - 1, iy - 1)
                        - 2.0 * at(ix, iy - 1)
                        - at(ix + 1, iy - 1)
                        + at(ix - 1, iy + 1)
                        + 2.0 * at(ix, iy + 1)
                        + at(ix + 1, iy + 1);
                    let mag = (gx * gx + gy * gy).sqrt();
                    if mag < thr {
                        continue;
                    }
                    // Tangent direction is perpendicular to gradient (gx, gy).
                    let angle = gx.atan2(-gy).to_degrees();
                    let norm = ((angle + 180.0) % 180.0).abs();
                    cells[y * out_w + x] = if !(22.5..157.5).contains(&norm) {
                        '-'
                    } else if (22.5..67.5).contains(&norm) {
                        '/'
                    } else if (67.5..112.5).contains(&norm) {
                        '|'
                    } else {
                        '\\'
                    };
                }
            }
            (out_w, out_h, cells)
        }
        kind => {
            let custom_vec: Vec<char> = opts.custom_chars.chars().collect();
            let ramp: Vec<char> = if kind == AsciiCharsetKind::Custom && custom_vec.len() >= 2 {
                custom_vec
            } else {
                kind.ramp().chars().collect()
            };
            let levels = (ramp.len().saturating_sub(1)).max(1) as f32;
            let mut grid = sample_density_grid(resized, opts);
            let mut cells = vec![' '; out_w * out_h];
            match opts.dither {
                AsciiDither::None => {
                    for i in 0..(out_w * out_h) {
                        let idx = (grid[i] * levels).round().clamp(0.0, levels) as usize;
                        cells[i] = ramp[idx];
                    }
                }
                AsciiDither::Bayer4x4 => {
                    for y in 0..out_h {
                        for x in 0..out_w {
                            let i = y * out_w + x;
                            let d = (grid[i] + (bayer4(x, y) - 0.5) / levels).clamp(0.0, 1.0);
                            let idx = (d * levels).round().clamp(0.0, levels) as usize;
                            cells[i] = ramp[idx];
                        }
                    }
                }
                AsciiDither::FloydSteinberg => {
                    for y in 0..out_h {
                        for x in 0..out_w {
                            let i = y * out_w + x;
                            let old = grid[i].clamp(0.0, 1.0);
                            let idx = (old * levels).round().clamp(0.0, levels) as usize;
                            let q = idx as f32 / levels;
                            let err = old - q;
                            cells[i] = ramp[idx];
                            if x + 1 < out_w {
                                grid[i + 1] += err * (7.0 / 16.0);
                            }
                            if y + 1 < out_h {
                                if x > 0 {
                                    grid[(y + 1) * out_w + (x - 1)] += err * (3.0 / 16.0);
                                }
                                grid[(y + 1) * out_w + x] += err * (5.0 / 16.0);
                                if x + 1 < out_w {
                                    grid[(y + 1) * out_w + (x + 1)] += err * (1.0 / 16.0);
                                }
                            }
                        }
                    }
                }
            }
            (out_w, out_h, cells)
        }
    }
}

/// Decodes raw image bytes into an RGBA8 buffer.
pub fn decode_image_to_rgba(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    image::load_from_memory(bytes)
        .map(|img| img.to_rgba8())
        .map_err(|err| format!("failed to decode image: {err}"))
}

/// Decodes raw image bytes and converts them directly into an ASCII character grid.
pub fn image_bytes_to_ascii_grid(
    bytes: &[u8],
    opts: &AsciiImageOptions,
) -> Result<(usize, usize, Vec<char>), String> {
    let img = decode_image_to_rgba(bytes)?;
    Ok(rgba_image_to_ascii_grid(&img, opts))
}

/// Writes a converted `(w, h, cells)` grid onto `ascii`, optionally resizing the board to match.
pub fn apply_ascii_grid_to_board(
    ascii: &mut AsciiArtboard,
    w: usize,
    h: usize,
    cells: Vec<char>,
    resize_board: bool,
) {
    let w = w.clamp(1, AsciiArtboard::MAX_GRID_DIM);
    let h = h.clamp(1, AsciiArtboard::MAX_GRID_DIM);
    if resize_board {
        let mut normalized = cells;
        normalized.resize(w * h, ' ');
        ascii.grid_width = w;
        ascii.grid_height = h;
        ascii.cells = Arc::new(normalized);
        return;
    }
    let copy_w = w.min(ascii.grid_width);
    let copy_h = h.min(ascii.grid_height);
    for y in 0..copy_h {
        for x in 0..copy_w {
            let ch = cells.get(y * w + x).copied().unwrap_or(' ');
            ascii.set_char(x, y, ch);
        }
    }
}

// ---------------------------------------------------------------------------
// BIG Text / ASCII Banner Generator
// ---------------------------------------------------------------------------

/// Rendering style for BIG text ASCII banners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsciiBannerFont {
    #[default]
    Block,
    Shadow,
    Classic,
    Slim,
}

impl AsciiBannerFont {
    pub const ALL: [Self; 4] = [Self::Block, Self::Shadow, Self::Classic, Self::Slim];

    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Shadow => "Shadow",
            Self::Classic => "Classic",
            Self::Slim => "Slim",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Shadow => "shadow",
            Self::Classic => "classic",
            Self::Slim => "slim",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "shadow" | "shade" => Self::Shadow,
            "classic" | "hash" | "ascii" => Self::Classic,
            "slim" | "compact" | "mini" => Self::Slim,
            _ => Self::Block,
        }
    }
}

/// 5×5 bitmap rows for uppercase ASCII letters, digits, and common symbols.
fn glyph_5x5(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b11111, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b11110, 0b10001, 0b11110],
        'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b01111],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b11110, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b11110, 0b10000, 0b10000],
        'G' => [0b01111, 0b10000, 0b10111, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        'I' => [0b11111, 0b00100, 0b00100, 0b00100, 0b11111],
        'J' => [0b00111, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b11100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b11110, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b11110, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b01110, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b01010, 0b00100, 0b01010, 0b10001],
        'Y' => [0b10001, 0b01010, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00010, 0b00100, 0b01000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b11001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00110, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b01110, 0b00001, 0b11110],
        '4' => [0b10010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b11110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000],
        '8' => [0b01110, 0b10001, 0b01110, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b01111, 0b00001, 0b01110],
        '!' => [0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00110, 0b00000, 0b00100],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100],
        ',' => [0b00000, 0b00000, 0b00000, 0b00100, 0b01000],
        ':' => [0b00000, 0b00100, 0b00000, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b11111, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b11111, 0b00100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00100, 0b01000, 0b10000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '(' => [0b00110, 0b01000, 0b01000, 0b01000, 0b00110],
        ')' => [0b01100, 0b00010, 0b00010, 0b00010, 0b01100],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b01110],
        '#' => [0b01010, 0b11111, 0b01010, 0b11111, 0b01010],
        '@' => [0b01110, 0b10001, 0b10111, 0b10000, 0b01110],
        '&' => [0b01100, 0b10010, 0b01100, 0b10010, 0b01101],
        '*' => [0b00000, 0b10101, 0b01110, 0b10101, 0b00000],
        ' ' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0b01110, 0b10001, 0b00110, 0b00000, 0b00100],
    }
}

/// Renders single-line `text` into a BIG ASCII banner using `font`.
pub fn render_ascii_banner(text: &str, font: AsciiBannerFont) -> Vec<String> {
    let chars: Vec<char> = text
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(32)
        .collect();
    if chars.is_empty() {
        return Vec::new();
    }

    let glyph_w = 5usize;
    let gap = 1usize;
    let total_w = chars.len() * glyph_w + chars.len().saturating_sub(1) * gap;
    let mut bitmap = vec![vec![false; total_w]; 5];

    for (idx, &ch) in chars.iter().enumerate() {
        let rows = glyph_5x5(ch);
        let x0 = idx * (glyph_w + gap);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..glyph_w {
                if (bits & (1 << (glyph_w - 1 - rx))) != 0 {
                    bitmap[ry][x0 + rx] = true;
                }
            }
        }
    }

    match font {
        AsciiBannerFont::Block => bitmap
            .into_iter()
            .map(|row| row.into_iter().map(|on| if on { '█' } else { ' ' }).collect())
            .collect(),
        AsciiBannerFont::Classic => bitmap
            .into_iter()
            .map(|row| row.into_iter().map(|on| if on { '#' } else { ' ' }).collect())
            .collect(),
        AsciiBannerFont::Shadow => {
            let mut out = vec![vec![' '; total_w + 1]; 6];
            for y in 0..5 {
                for x in 0..total_w {
                    if bitmap[y][x] {
                        out[y][x] = '▓';
                        if out[y + 1][x + 1] == ' ' {
                            out[y + 1][x + 1] = '░';
                        }
                    }
                }
            }
            out.into_iter()
                .map(|row| row.into_iter().collect())
                .collect()
        }
        AsciiBannerFont::Slim => {
            let mut out = Vec::with_capacity(3);
            for pair in 0..3 {
                let top_y = pair * 2;
                let bot_y = top_y + 1;
                let mut line = String::with_capacity(total_w);
                for x in 0..total_w {
                    let top = bitmap.get(top_y).is_some_and(|r| r[x]);
                    let bot = bitmap.get(bot_y).is_some_and(|r| r[x]);
                    line.push(match (top, bot) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => ' ',
                    });
                }
                out.push(line);
            }
            out
        }
    }
}

/// Stamps a BIG text banner onto `ascii` at `(x, y)`. Returns `true` if any cell changed.
pub fn stamp_ascii_banner(
    ascii: &mut AsciiArtboard,
    x: usize,
    y: usize,
    text: &str,
    font: AsciiBannerFont,
    resize_to_fit: bool,
) -> bool {
    let lines = render_ascii_banner(text, font);
    if lines.is_empty() {
        return false;
    }
    let bw = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let bh = lines.len();
    if resize_to_fit {
        let req_w = (x + bw + 1).min(AsciiArtboard::MAX_GRID_DIM);
        let req_h = (y + bh + 1).min(AsciiArtboard::MAX_GRID_DIM);
        if req_w > ascii.grid_width || req_h > ascii.grid_height {
            ascii.resize_grid(ascii.grid_width.max(req_w), ascii.grid_height.max(req_h));
        }
    }
    let mut changed = false;
    for (row, line) in lines.iter().enumerate() {
        let gy = y + row;
        if gy >= ascii.grid_height {
            break;
        }
        for (col, ch) in line.chars().enumerate() {
            if ch == ' ' {
                continue;
            }
            let gx = x + col;
            if gx >= ascii.grid_width {
                break;
            }
            changed |= ascii.set_char(gx, gy, ch);
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// AsciiUI-inspired Component Stamps
// ---------------------------------------------------------------------------

/// A reusable UI / wireframe stamp authored in Light box-drawing glyphs.
#[derive(Clone, Copy, Debug)]
pub struct AsciiUiStamp {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub lines: &'static [&'static str],
}

pub const ALL_ASCII_UI_STAMPS: &[AsciiUiStamp] = &[
    AsciiUiStamp {
        id: "window",
        label: "Window",
        category: "Containers",
        lines: &[
            "┌──────────────────┐",
            "│ ● ● ●  Title     │",
            "├──────────────────┤",
            "│                  │",
            "│  Content area    │",
            "│                  │",
            "└──────────────────┘",
        ],
    },
    AsciiUiStamp {
        id: "card",
        label: "Card",
        category: "Containers",
        lines: &[
            "┌────────────────┐",
            "│ Title          │",
            "│ Subtitle text  │",
            "├────────────────┤",
            "│ [ Action ]     │",
            "└────────────────┘",
        ],
    },
    AsciiUiStamp {
        id: "modal",
        label: "Modal Dialog",
        category: "Containers",
        lines: &[
            "┌────────────────────┐",
            "│ Confirm Action   × │",
            "├────────────────────┤",
            "│ Are you sure?      │",
            "│   [Cancel]  [ OK ] │",
            "└────────────────────┘",
        ],
    },
    AsciiUiStamp {
        id: "callout",
        label: "Callout",
        category: "Containers",
        lines: &[
            "┌──────────────────┐",
            "│ ! Note           │",
            "│ Helpful message  │",
            "└──────────────────┘",
        ],
    },
    AsciiUiStamp {
        id: "button",
        label: "Button",
        category: "Controls",
        lines: &["┌────────────┐", "│   Submit   │", "└────────────┘"],
    },
    AsciiUiStamp {
        id: "input",
        label: "Input Field",
        category: "Controls",
        lines: &["Label", "┌──────────────────┐", "│ Search...        │", "└──────────────────┘"],
    },
    AsciiUiStamp {
        id: "badge",
        label: "Badges",
        category: "Controls",
        lines: &["[ NEW ]  [ BETA ]  [ OK ]"],
    },
    AsciiUiStamp {
        id: "checklist",
        label: "Checklist",
        category: "Controls",
        lines: &[
            "[x] Design layout",
            "[x] Build engine",
            "[ ] Ship release",
        ],
    },
    AsciiUiStamp {
        id: "progress",
        label: "Progress Bar",
        category: "Data & Flow",
        lines: &["Loading  [████████░░░░]  67%"],
    },
    AsciiUiStamp {
        id: "bar_chart",
        label: "Bar Chart",
        category: "Data & Flow",
        lines: &[
            "Q1 ██████      120",
            "Q2 ██████████  200",
            "Q3 ███████     145",
            "Q4 ████████████ 240",
        ],
    },
    AsciiUiStamp {
        id: "sparkline",
        label: "Sparkline",
        category: "Data & Flow",
        lines: &["Latency  ▁▂▃▂▅▇▅▃▂▆▄  24ms"],
    },
    AsciiUiStamp {
        id: "flow_node",
        label: "Flow Nodes",
        category: "Data & Flow",
        lines: &[
            "┌──────┐   ┌──────┐",
            "│ In   ├──▶│ Out  │",
            "└──────┘   └──────┘",
        ],
    },
];

pub fn find_ascii_ui_stamp(id: &str) -> Option<&'static AsciiUiStamp> {
    ALL_ASCII_UI_STAMPS
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(id.trim()))
}

pub fn stamp_ascii_ui(
    ascii: &mut AsciiArtboard,
    x: usize,
    y: usize,
    stamp: &AsciiUiStamp,
    style: AsciiBoxStyle,
) {
    stamp_template_styled(ascii, x, y, stamp.lines, style);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient_image(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, _y| {
            let v = ((x as f32 / (w - 1).max(1) as f32) * 255.0).round() as u8;
            image::Rgba([v, v, v, 255])
        })
    }

    #[test]
    fn image_to_ascii_modes_and_dithers_work() {
        let img = gradient_image(40, 20);
        for charset in [
            AsciiCharsetKind::Standard,
            AsciiCharsetKind::Blocks,
            AsciiCharsetKind::Braille,
            AsciiCharsetKind::Binary,
            AsciiCharsetKind::Custom,
        ] {
            for dither in AsciiDither::ALL {
                let opts = AsciiImageOptions {
                    charset,
                    custom_chars: " .#".to_string(),
                    dither,
                    width: 20,
                    height: Some(8),
                    ..Default::default()
                };
                let (w, h, cells) = rgba_image_to_ascii_grid(&img, &opts);
                assert_eq!((w, h), (20, 8));
                assert_eq!(cells.len(), 160);
            }
        }

        // Standard ramp: left is black (dense '@'), right is white (' ').
        let std_opts = AsciiImageOptions {
            charset: AsciiCharsetKind::Standard,
            width: 10,
            height: Some(4),
            invert: false,
            ..Default::default()
        };
        let (w, _h, cells) = rgba_image_to_ascii_grid(&img, &std_opts);
        assert_eq!(cells[0], '@');
        assert_eq!(cells[w - 1], ' ');

        // Invert flips black/white mapping.
        let inv_opts = AsciiImageOptions {
            invert: true,
            ..std_opts
        };
        let (_w, _h, inv_cells) = rgba_image_to_ascii_grid(&img, &inv_opts);
        assert_eq!(inv_cells[0], ' ');
        assert_eq!(inv_cells[w - 1], '@');

        // Edge mode detects a sharp vertical boundary.
        let step = image::RgbaImage::from_fn(24, 12, |x, _y| {
            let v = if x < 12 { 0 } else { 255 };
            image::Rgba([v, v, v, 255])
        });
        let edge_opts = AsciiImageOptions {
            charset: AsciiCharsetKind::Edge,
            width: 24,
            height: Some(12),
            threshold: 0.3,
            ..Default::default()
        };
        let (_ew, _eh, edge_cells) = rgba_image_to_ascii_grid(&step, &edge_opts);
        assert!(edge_cells.contains(&'|'));
    }

    #[test]
    fn banner_fonts_and_ui_stamps_render_and_stamp() {
        for font in AsciiBannerFont::ALL {
            let lines = render_ascii_banner("HI!", font);
            assert!(!lines.is_empty());
            let mut board = AsciiArtboard::new();
            assert!(stamp_ascii_banner(&mut board, 1, 1, "HI!", font, true));
        }

        assert!(ALL_ASCII_UI_STAMPS.len() >= 12);
        for stamp in ALL_ASCII_UI_STAMPS {
            assert!(find_ascii_ui_stamp(stamp.id).is_some());
            let mut board = AsciiArtboard::new();
            stamp_ascii_ui(&mut board, 0, 0, stamp, AsciiBoxStyle::Double);
            assert!(board.cells.iter().any(|&c| c != ' '));
        }
    }

    #[test]
    fn proxy_and_cached_conversion_reuse_buffer() {
        let large = gradient_image(1200, 600);
        let proxy = prepare_ascii_proxy_image(&large);
        assert!(proxy.width() <= ASCII_PROXY_MAX_EDGE);
        assert!(proxy.height() <= ASCII_PROXY_MAX_EDGE);
        assert_eq!(proxy.width(), 512);
        assert_eq!(proxy.height(), 256);

        let mut cache = None;
        let mut opts = AsciiImageOptions {
            width: 32,
            height: Some(12),
            ..Default::default()
        };
        let (w1, h1, _) = rgba_image_to_ascii_grid_cached(&proxy, &opts, &mut cache);
        assert_eq!((w1, h1), (32, 12));
        let ptr_before = cache.as_ref().unwrap().2.as_ptr();

        // Changing brightness/contrast/dither must reuse the exact same cached buffer.
        opts.brightness = 0.25;
        opts.contrast = 0.3;
        opts.dither = AsciiDither::Bayer4x4;
        let _ = rgba_image_to_ascii_grid_cached(&proxy, &opts, &mut cache);
        assert_eq!(cache.as_ref().unwrap().2.as_ptr(), ptr_before);

        // Changing width updates the cached dimensions.
        opts.width = 48;
        let (w2, h2, _) = rgba_image_to_ascii_grid_cached(&proxy, &opts, &mut cache);
        assert_eq!((w2, h2), (48, 12));
        assert_eq!(cache.as_ref().unwrap().0, 48);
    }
}
