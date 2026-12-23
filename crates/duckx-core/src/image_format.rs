//! Unified image format registry, magic-byte detectors, and header-only dimension parsing.
//!
//! Covers standard web formats plus VFX/game-dev/photo formats modeled on Blender (`imbuf`)
//! and PhotoCraft (`craft-image-codecs`): PNG, JPEG, WebP, GIF, BMP, ICO, TIFF, EXR, TGA,
//! HDR (Radiance RGBE), QOI, PNM/PAM/PFM, Farbfeld, DDS, PSD/PSB, SGI/Iris, DPX, and Cineon.

use std::io::Cursor;
use std::path::Path;

/// All lowercase image file extensions recognized by Duckx Canvas (without leading dots).
pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif", "tiff", "exr", "tga", "hdr",
    "pic", "qoi", "pnm", "ppm", "pgm", "pbm", "pam", "pfm", "ff", "dds", "psd", "psb", "sgi",
    "rgb", "rgba", "bw", "int", "inta", "dpx", "cin",
];

/// Returns `true` if `ext` (case-insensitive, optional leading `.`) is a supported image extension.
pub fn is_supported_image_extension(ext: &str) -> bool {
    let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    SUPPORTED_IMAGE_EXTENSIONS.contains(&norm.as_str())
}

/// Returns `true` if `path` has a supported image file extension.
pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_supported_image_extension)
}

pub fn is_tiff_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"II\x2A\x00")
        || bytes.starts_with(b"MM\x00\x2A")
        || bytes.starts_with(b"II\x2B\x00")
        || bytes.starts_with(b"MM\x00\x2B")
}

pub fn is_exr_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x76, 0x2F, 0x31, 0x01])
}

pub fn is_psd_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 26
        && bytes.starts_with(b"8BPS")
        && matches!(u16::from_be_bytes([bytes[4], bytes[5]]), 1 | 2)
}

pub fn is_sgi_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 512 || bytes[0] != 0x01 || bytes[1] != 0xDA {
        return false;
    }
    let storage = bytes[2];
    let bpc = bytes[3];
    let dim = u16::from_be_bytes([bytes[4], bytes[5]]);
    let xsize = u16::from_be_bytes([bytes[6], bytes[7]]);
    let ysize = u16::from_be_bytes([bytes[8], bytes[9]]);
    let zsize = u16::from_be_bytes([bytes[10], bytes[11]]);
    let colormap = u32::from_be_bytes([bytes[104], bytes[105], bytes[106], bytes[107]]);
    storage <= 1
        && matches!(bpc, 1 | 2)
        && (1..=3).contains(&dim)
        && xsize > 0
        && ysize > 0
        && (1..=4).contains(&zsize)
        && colormap == 0
}

pub fn is_dpx_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2048 && (bytes.starts_with(b"SDPX") || bytes.starts_with(b"XPDS"))
}

pub fn is_cineon_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2048
        && (bytes.starts_with(&[0x80, 0x2A, 0x5F, 0xD7])
            || bytes.starts_with(&[0xD7, 0x5F, 0x2A, 0x80]))
}

pub fn is_pfm_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 9
        && (bytes.starts_with(b"PF") || bytes.starts_with(b"Pf"))
        && bytes[2].is_ascii_whitespace()
}

pub fn is_dds_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 128
        && bytes.starts_with(b"DDS ")
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) == 124
}

fn is_pnm_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 3
        && bytes[0] == b'P'
        && matches!(bytes[1], b'1'..=b'7')
        && bytes[2].is_ascii_whitespace()
}

fn is_known_magic_non_tga(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"BM")
        || bytes.starts_with(&[0x00, 0x00, 0x01, 0x00])
        || is_tiff_bytes(bytes)
        || is_exr_bytes(bytes)
        || bytes.starts_with(b"#?RADIANCE")
        || bytes.starts_with(b"#?RGBE")
        || bytes.starts_with(b"qoif")
        || bytes.starts_with(b"farbfeld")
        || is_pnm_magic(bytes)
        || is_psd_bytes(bytes)
        || is_sgi_bytes(bytes)
        || is_dpx_bytes(bytes)
        || is_cineon_bytes(bytes)
        || is_pfm_bytes(bytes)
        || is_dds_bytes(bytes)
}

/// Conservative header/footer check for TGA (Truevision Targa), which has no fixed magic bytes.
pub fn is_tga_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 18 || is_known_magic_non_tga(bytes) {
        return false;
    }
    let id_len = bytes[0] as usize;
    let color_map_type = bytes[1];
    let image_type = bytes[2];
    if color_map_type > 1 || !matches!(image_type, 1 | 2 | 3 | 9 | 10 | 11) {
        return false;
    }
    let cmap_len = u16::from_le_bytes([bytes[5], bytes[6]]) as usize;
    let cmap_entry_size = bytes[7];
    let width = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let height = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
    let bpp = bytes[16];
    if width == 0 || height == 0 || !matches!(bpp, 8 | 15 | 16 | 24 | 32) {
        return false;
    }
    let cmap_bytes = if color_map_type == 1 {
        if cmap_len == 0 || !matches!(cmap_entry_size, 15 | 16 | 24 | 32) {
            return false;
        }
        let entry_bytes = (cmap_entry_size as usize).div_ceil(8);
        let Some(total) = cmap_len.checked_mul(entry_bytes) else {
            return false;
        };
        total
    } else {
        if cmap_len != 0 || matches!(image_type, 1 | 9) {
            return false;
        }
        0
    };
    let Some(header_end) = 18usize.checked_add(id_len).and_then(|v| v.checked_add(cmap_bytes)) else {
        return false;
    };
    if bytes.len() <= header_end {
        return false;
    }
    // TGA 2.0 footer signature.
    if bytes.len() >= 44 && &bytes[bytes.len() - 18..] == b"TRUEVISION-XFILE.\0" {
        return true;
    }
    // TGA 1.0 sanity check: uncompressed must have enough bytes for all pixels; RLE needs >= 1 byte.
    match image_type {
        1..=3 => {
            let bpp_bytes = (bpp as usize).div_ceil(8);
            let Some(pixel_bytes) = width
                .checked_mul(height)
                .and_then(|px| px.checked_mul(bpp_bytes))
            else {
                return false;
            };
            header_end
                .checked_add(pixel_bytes)
                .is_some_and(|need| bytes.len() >= need)
        }
        9..=11 => bytes.len() > header_end,
        _ => false,
    }
}

/// Detects the canonical lowercase file extension for encoded image bytes.
pub fn detect_image_asset_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("ico")
    } else if is_tiff_bytes(bytes) {
        Some("tif")
    } else if is_exr_bytes(bytes) {
        Some("exr")
    } else if bytes.starts_with(b"qoif") {
        Some("qoi")
    } else if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        Some("hdr")
    } else if bytes.starts_with(b"farbfeld") {
        Some("ff")
    } else if is_dds_bytes(bytes) {
        Some("dds")
    } else if is_psd_bytes(bytes) {
        if u16::from_be_bytes([bytes[4], bytes[5]]) == 2 {
            Some("psb")
        } else {
            Some("psd")
        }
    } else if is_dpx_bytes(bytes) {
        Some("dpx")
    } else if is_cineon_bytes(bytes) {
        Some("cin")
    } else if is_sgi_bytes(bytes) {
        Some("sgi")
    } else if is_pfm_bytes(bytes) {
        Some("pfm")
    } else if is_pnm_magic(bytes) {
        match bytes[1] {
            b'7' => Some("pam"),
            b'3' | b'6' => Some("ppm"),
            b'2' | b'5' => Some("pgm"),
            b'1' | b'4' => Some("pbm"),
            _ => None,
        }
    } else if is_tga_bytes(bytes) {
        Some("tga")
    } else {
        None
    }
}

fn read_u32_endian(bytes: &[u8], offset: usize, big_endian: bool) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    let arr = [slice[0], slice[1], slice[2], slice[3]];
    Some(if big_endian {
        u32::from_be_bytes(arr)
    } else {
        u32::from_le_bytes(arr)
    })
}

fn psd_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_psd_bytes(bytes) {
        return None;
    }
    let height = u32::from_be_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    let width = u32::from_be_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
    (width > 0 && height > 0).then_some((width, height))
}

fn sgi_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_sgi_bytes(bytes) {
        return None;
    }
    let width = u16::from_be_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_be_bytes([bytes[8], bytes[9]]) as u32;
    (width > 0 && height > 0).then_some((width, height))
}

fn dpx_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_dpx_bytes(bytes) {
        return None;
    }
    let big_endian = bytes.starts_with(b"SDPX");
    let width = read_u32_endian(bytes, 772, big_endian)?;
    let height = read_u32_endian(bytes, 776, big_endian)?;
    (width > 0 && height > 0).then_some((width, height))
}

fn cineon_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_cineon_bytes(bytes) {
        return None;
    }
    let big_endian = bytes.starts_with(&[0x80, 0x2A, 0x5F, 0xD7]);
    let width = read_u32_endian(bytes, 200, big_endian)?;
    let height = read_u32_endian(bytes, 204, big_endian)?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Parses a PFM header returning `(channels, width, height, scale, data_offset)`.
pub fn parse_pfm_header(bytes: &[u8]) -> Option<(u8, u32, u32, f32, usize)> {
    if !is_pfm_bytes(bytes) {
        return None;
    }
    let channels = if bytes[1] == b'F' { 3 } else { 1 };
    let mut pos = 2usize;

    fn next_token<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a str> {
        while *pos < bytes.len() {
            if bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            } else if bytes[*pos] == b'#' {
                while *pos < bytes.len() && bytes[*pos] != b'\n' {
                    *pos += 1;
                }
            } else {
                break;
            }
        }
        let start = *pos;
        while *pos < bytes.len() && !bytes[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
        if start == *pos {
            return None;
        }
        std::str::from_utf8(&bytes[start..*pos]).ok()
    }

    let width: u32 = next_token(bytes, &mut pos)?.parse().ok()?;
    let height: u32 = next_token(bytes, &mut pos)?.parse().ok()?;
    let scale: f32 = next_token(bytes, &mut pos)?.parse().ok()?;
    if width == 0 || height == 0 || !scale.is_finite() || scale == 0.0 {
        return None;
    }
    // Single whitespace terminator after scale (handle CRLF cleanly).
    if pos < bytes.len() && bytes[pos] == b'\r' {
        pos += 1;
    }
    if pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    } else {
        return None;
    }
    Some((channels, width, height, scale, pos))
}

fn dds_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_dds_bytes(bytes) {
        return None;
    }
    let height = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    let width = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    (width > 0 && height > 0).then_some((width, height))
}

/// Reads pixel `(width, height)` from headers only across all supported image formats.
pub fn image_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    if let Some(dims) = psd_dimensions(bytes) {
        return Some(dims);
    }
    if let Some(dims) = sgi_dimensions(bytes) {
        return Some(dims);
    }
    if let Some(dims) = dpx_dimensions(bytes) {
        return Some(dims);
    }
    if let Some(dims) = cineon_dimensions(bytes) {
        return Some(dims);
    }
    if let Some((_, w, h, _, _)) = parse_pfm_header(bytes) {
        return Some((w, h));
    }
    if let Some(dims) = dds_dimensions(bytes) {
        return Some(dims);
    }
    if let Ok(reader) = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()
        && let Ok((w, h)) = reader.into_dimensions()
        && w > 0
        && h > 0
    {
        return Some((w, h));
    }
    if is_tga_bytes(bytes) {
        let w = u16::from_le_bytes([bytes[12], bytes[13]]) as u32;
        let h = u16::from_le_bytes([bytes[14], bytes[15]]) as u32;
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    None
}

/// Fast header/chunk check for multi-frame GIF (`GIF87a`/`GIF89a` with ≥ 2 image descriptors).
pub fn is_animated_gif_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 14 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return false;
    }
    let packed = bytes[10];
    let mut pos = 13usize;
    if (packed & 0x80) != 0 {
        let gct_size = 3usize << ((packed & 0x07) as usize + 1);
        pos = match pos.checked_add(gct_size) {
            Some(p) if p <= bytes.len() => p,
            _ => return false,
        };
    }

    let mut image_count = 0u32;
    while pos < bytes.len() {
        match bytes[pos] {
            0x2C => {
                // Image Descriptor: 10 bytes + optional Local Color Table + LZW min code size + sub-blocks.
                image_count += 1;
                if image_count >= 2 {
                    return true;
                }
                if pos + 10 > bytes.len() {
                    return false;
                }
                let local_packed = bytes[pos + 9];
                pos += 10;
                if (local_packed & 0x80) != 0 {
                    let lct_size = 3usize << ((local_packed & 0x07) as usize + 1);
                    pos = match pos.checked_add(lct_size) {
                        Some(p) if p <= bytes.len() => p,
                        _ => return false,
                    };
                }
                // LZW minimum code size byte
                if pos >= bytes.len() {
                    return false;
                }
                pos += 1;
                // Skip data sub-blocks
                while pos < bytes.len() {
                    let block_len = bytes[pos] as usize;
                    pos += 1;
                    if block_len == 0 {
                        break;
                    }
                    pos = match pos.checked_add(block_len) {
                        Some(p) if p <= bytes.len() => p,
                        _ => return false,
                    };
                }
            }
            0x21 => {
                // Extension introducer + label + sub-blocks
                if pos + 2 > bytes.len() {
                    return false;
                }
                pos += 2;
                while pos < bytes.len() {
                    let block_len = bytes[pos] as usize;
                    pos += 1;
                    if block_len == 0 {
                        break;
                    }
                    pos = match pos.checked_add(block_len) {
                        Some(p) if p <= bytes.len() => p,
                        _ => return false,
                    };
                }
            }
            0x3B => break, // GIF trailer
            _ => return false,
        }
    }
    false
}

/// Fast chunk check for APNG (PNG containing an `acTL` chunk with `num_frames > 1` before `IDAT`).
pub fn is_apng_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 8 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let chunk_len =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let Some(next_pos) = data_start
            .checked_add(chunk_len)
            .and_then(|end| end.checked_add(4))
        else {
            return false;
        };
        if next_pos > bytes.len() {
            return false;
        }
        if chunk_type == b"acTL" && chunk_len >= 8 {
            let num_frames = u32::from_be_bytes([
                bytes[data_start],
                bytes[data_start + 1],
                bytes[data_start + 2],
                bytes[data_start + 3],
            ]);
            return num_frames > 1;
        }
        if chunk_type == b"IDAT" || chunk_type == b"IEND" {
            return false;
        }
        pos = next_pos;
    }
    false
}

/// Fast RIFF chunk check for animated WebP (`VP8X` animation flag or ≥ 2 `ANMF` chunks).
pub fn is_animated_webp_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 20 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let mut pos = 12usize;
    let mut has_anim_flag = false;
    let mut anmf_count = 0u32;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let chunk_len = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let data_start = pos + 8;
        let padded_len = chunk_len.saturating_add(chunk_len & 1);
        let Some(next_pos) = data_start.checked_add(padded_len) else {
            break;
        };
        if data_start + chunk_len > bytes.len() {
            break;
        }
        if fourcc == b"VP8X" && chunk_len >= 10 {
            has_anim_flag = (bytes[data_start] & 0x02) != 0;
        } else if fourcc == b"ANMF" {
            anmf_count += 1;
            if anmf_count >= 2 {
                return true;
            }
        }
        pos = next_pos;
    }
    has_anim_flag && anmf_count > 1
}

/// Returns `true` when `bytes` encodes a supported multi-frame animated image
/// (GIF, Animated WebP, or APNG with more than 1 frame).
pub fn is_animated_image_bytes(bytes: &[u8]) -> bool {
    is_animated_gif_bytes(bytes) || is_apng_bytes(bytes) || is_animated_webp_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_extensions_case_insensitively() {
        for ext in ["png", "PNG", ".jpg", "exr", "tga", "HDR", "qoi", "pfm", "psd", "psb", "sgi", "dpx", "cin", "dds", "ff"] {
            assert!(is_supported_image_extension(ext), "expected {ext} to be supported");
        }
        assert!(!is_supported_image_extension("rs"));
        assert!(!is_supported_image_extension("exe"));
        assert!(is_supported_image_path(Path::new("textures/albedo.TGA")));
        assert!(!is_supported_image_path(Path::new("src/main.rs")));
    }

    #[test]
    fn detects_magic_and_dimensions_for_extended_formats() {
        // PSD v1
        let mut psd = vec![0u8; 32];
        psd[0..4].copy_from_slice(b"8BPS");
        psd[4..6].copy_from_slice(&1u16.to_be_bytes());
        psd[14..18].copy_from_slice(&48u32.to_be_bytes());
        psd[18..22].copy_from_slice(&64u32.to_be_bytes());
        assert!(is_psd_bytes(&psd));
        assert_eq!(detect_image_asset_extension(&psd), Some("psd"));
        assert_eq!(image_dimensions_from_bytes(&psd), Some((64, 48)));

        // PSB v2
        psd[4..6].copy_from_slice(&2u16.to_be_bytes());
        assert_eq!(detect_image_asset_extension(&psd), Some("psb"));

        // SGI
        let mut sgi = vec![0u8; 512];
        sgi[0..2].copy_from_slice(&[0x01, 0xDA]);
        sgi[2] = 0; // verbatim
        sgi[3] = 1; // 8-bit
        sgi[4..6].copy_from_slice(&3u16.to_be_bytes());
        sgi[6..8].copy_from_slice(&32u16.to_be_bytes());
        sgi[8..10].copy_from_slice(&16u16.to_be_bytes());
        sgi[10..12].copy_from_slice(&4u16.to_be_bytes());
        assert!(is_sgi_bytes(&sgi));
        assert_eq!(detect_image_asset_extension(&sgi), Some("sgi"));
        assert_eq!(image_dimensions_from_bytes(&sgi), Some((32, 16)));

        // DPX BE
        let mut dpx = vec![0u8; 2048];
        dpx[0..4].copy_from_slice(b"SDPX");
        dpx[772..776].copy_from_slice(&128u32.to_be_bytes());
        dpx[776..780].copy_from_slice(&72u32.to_be_bytes());
        assert!(is_dpx_bytes(&dpx));
        assert_eq!(detect_image_asset_extension(&dpx), Some("dpx"));
        assert_eq!(image_dimensions_from_bytes(&dpx), Some((128, 72)));

        // Cineon BE
        let mut cin = vec![0u8; 2048];
        cin[0..4].copy_from_slice(&[0x80, 0x2A, 0x5F, 0xD7]);
        cin[200..204].copy_from_slice(&96u32.to_be_bytes());
        cin[204..208].copy_from_slice(&54u32.to_be_bytes());
        assert!(is_cineon_bytes(&cin));
        assert_eq!(detect_image_asset_extension(&cin), Some("cin"));
        assert_eq!(image_dimensions_from_bytes(&cin), Some((96, 54)));

        // PFM
        let pfm = b"PF\n4 2\n-1.0\n";
        assert!(is_pfm_bytes(pfm));
        assert_eq!(detect_image_asset_extension(pfm), Some("pfm"));
        assert_eq!(image_dimensions_from_bytes(pfm), Some((4, 2)));

        // DDS
        let mut dds = vec![0u8; 128];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&16u32.to_le_bytes());
        dds[16..20].copy_from_slice(&32u32.to_le_bytes());
        assert!(is_dds_bytes(&dds));
        assert_eq!(detect_image_asset_extension(&dds), Some("dds"));
        assert_eq!(image_dimensions_from_bytes(&dds), Some((32, 16)));

        // TGA 1.0 uncompressed 2x2 RGBA
        let mut tga = vec![0u8; 18 + 2 * 2 * 4];
        tga[2] = 2; // uncompressed true-color
        tga[12..14].copy_from_slice(&2u16.to_le_bytes());
        tga[14..16].copy_from_slice(&2u16.to_le_bytes());
        tga[16] = 32;
        assert!(is_tga_bytes(&tga));
        assert_eq!(detect_image_asset_extension(&tga), Some("tga"));
        assert_eq!(image_dimensions_from_bytes(&tga), Some((2, 2)));

        // Non-image random bytes must not false-positive as TGA.
        assert!(!is_tga_bytes(b"hello world, this is plain text!"));
        assert_eq!(detect_image_asset_extension(b"hello world"), None);
    }

    #[test]
    fn detects_animated_gif_apng_and_webp_headers() {
        assert!(is_supported_image_extension("apng"));

        // Minimal 1-frame GIF vs 2-frame GIF.
        let mut gif1 = Vec::new();
        gif1.extend_from_slice(b"GIF89a");
        gif1.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0]); // LSD without GCT
        gif1.push(0x2C); // Image Descriptor #1
        gif1.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0, 0]);
        gif1.push(2); // LZW min code size
        gif1.extend_from_slice(&[2, 0x4C, 0x01, 0]); // sub-block + terminator
        let mut gif2 = gif1.clone();
        gif1.push(0x3B);
        gif2.push(0x2C); // Image Descriptor #2
        gif2.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0, 0]);
        gif2.push(2);
        gif2.extend_from_slice(&[2, 0x4C, 0x01, 0, 0x3B]);
        assert!(!is_animated_gif_bytes(&gif1));
        assert!(!is_animated_image_bytes(&gif1));
        assert!(is_animated_gif_bytes(&gif2));
        assert!(is_animated_image_bytes(&gif2));

        // APNG chunk check: acTL with num_frames = 1 vs 3 before IDAT.
        let build_png = |actl_frames: Option<u32>| {
            let mut buf = Vec::new();
            buf.extend_from_slice(b"\x89PNG\r\n\x1a\n");
            // Dummy IHDR (13 bytes)
            buf.extend_from_slice(&13u32.to_be_bytes());
            buf.extend_from_slice(b"IHDR");
            buf.extend_from_slice(&[0u8; 13]);
            buf.extend_from_slice(&[0u8; 4]);
            if let Some(frames) = actl_frames {
                buf.extend_from_slice(&8u32.to_be_bytes());
                buf.extend_from_slice(b"acTL");
                buf.extend_from_slice(&frames.to_be_bytes());
                buf.extend_from_slice(&0u32.to_be_bytes());
                buf.extend_from_slice(&[0u8; 4]);
            }
            buf.extend_from_slice(&0u32.to_be_bytes());
            buf.extend_from_slice(b"IDAT");
            buf.extend_from_slice(&[0u8; 4]);
            buf
        };
        assert!(!is_apng_bytes(&build_png(None)));
        assert!(!is_apng_bytes(&build_png(Some(1))));
        assert!(is_apng_bytes(&build_png(Some(3))));
        assert!(is_animated_image_bytes(&build_png(Some(3))));

        // Animated WebP: VP8X animation flag + 2 ANMF chunks.
        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&0u32.to_le_bytes()); // placeholder size
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(b"VP8X");
        webp.extend_from_slice(&10u32.to_le_bytes());
        webp.extend_from_slice(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for _ in 0..2 {
            webp.extend_from_slice(b"ANMF");
            webp.extend_from_slice(&4u32.to_le_bytes());
            webp.extend_from_slice(&[0u8; 4]);
        }
        assert!(is_animated_webp_bytes(&webp));
        assert!(is_animated_image_bytes(&webp));
    }
}
