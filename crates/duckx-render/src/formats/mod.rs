//! Clean-room pure-Rust decoders and header metadata inspectors for extended raster formats.
//!
//! Covers formats not decoded (or only partially decoded) by `image` 0.25:
//! - PSD / PSB (merged image data, raw & PackBits RLE, 8/16/32f, Gray/Indexed/RGB/CMYK, extra IRB channels)
//! - SGI / Iris (verbatim & RLE, 8/16-bit, 1–4 channels)
//! - DPX / Cineon (big- & little-endian, 8/10/12/16-bit)
//! - PFM (Portable Float Map, `PF`/`Pf`, LE/BE)
//! - DDS (DXT1/3/5 via `image` + uncompressed legacy bitmask & DX10 fallback)

pub mod dds;
pub mod dpx;
pub mod pfm;
pub mod psd;
pub mod sgi;

pub(crate) const MAX_DECODE_DIM: u32 = 32_768;
pub(crate) const MAX_DECODE_PIXELS: usize = 67_108_864;

pub(crate) fn validate_dimensions(width: u32, height: u32, fmt: &str) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err(format!("{fmt} has zero dimensions"));
    }
    if width > MAX_DECODE_DIM || height > MAX_DECODE_DIM {
        return Err(format!("{fmt} dimensions {width}x{height} exceed limit"));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("{fmt} dimensions overflow"))?;
    if pixels > MAX_DECODE_PIXELS {
        return Err(format!("{fmt} pixel count {pixels} exceeds limit"));
    }
    Ok(pixels)
}

pub(crate) fn f32_to_u8(v: f32) -> u8 {
    if v.is_finite() {
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use crate::decode_image_bytes;
    use crate::image_export::tiff::build_photoshop_channel_irb;
    use crate::inspect_image_metadata;

    fn packbits_literal(data: &[u8]) -> Vec<u8> {
        let mut out = vec![(data.len() - 1) as u8];
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn psd_v1_raw_rgb_and_packbits_rgba_with_extra_irb_channel() {
        // 2x1 RGB Raw PSD
        let mut psd = Vec::new();
        psd.extend_from_slice(b"8BPS");
        psd.extend_from_slice(&1u16.to_be_bytes()); // v1
        psd.extend_from_slice(&[0u8; 6]);
        psd.extend_from_slice(&3u16.to_be_bytes()); // RGB
        psd.extend_from_slice(&1u32.to_be_bytes()); // h=1
        psd.extend_from_slice(&2u32.to_be_bytes()); // w=2
        psd.extend_from_slice(&8u16.to_be_bytes()); // depth=8
        psd.extend_from_slice(&3u16.to_be_bytes()); // mode=RGB
        psd.extend_from_slice(&0u32.to_be_bytes()); // color mode len
        psd.extend_from_slice(&0u32.to_be_bytes()); // IRB len
        psd.extend_from_slice(&0u32.to_be_bytes()); // layer len
        psd.extend_from_slice(&0u16.to_be_bytes()); // compression=raw
        psd.extend_from_slice(&[10, 20, 30, 40, 50, 60]); // R, G, B planes

        let meta = inspect_image_metadata(&psd).unwrap();
        assert_eq!(meta.format, "PSD");
        assert_eq!(meta.dimensions, (2, 1));
        assert_eq!(meta.base_channels, "RGB");
        let dec = decode_image_bytes(&psd).unwrap();
        assert_eq!(&dec.rgba[..], &[10, 30, 50, 255, 20, 40, 60, 255]);

        // 2x1 PackBits RGBA + custom extra channel ("Roughness")
        let irb = build_photoshop_channel_irb(&["Roughness"], true);
        let mut psd2 = Vec::new();
        psd2.extend_from_slice(b"8BPS");
        psd2.extend_from_slice(&1u16.to_be_bytes());
        psd2.extend_from_slice(&[0u8; 6]);
        psd2.extend_from_slice(&5u16.to_be_bytes()); // RGBA + 1 extra
        psd2.extend_from_slice(&1u32.to_be_bytes());
        psd2.extend_from_slice(&2u32.to_be_bytes());
        psd2.extend_from_slice(&8u16.to_be_bytes());
        psd2.extend_from_slice(&3u16.to_be_bytes()); // RGB
        psd2.extend_from_slice(&0u32.to_be_bytes());
        psd2.extend_from_slice(&(irb.len() as u32).to_be_bytes());
        psd2.extend_from_slice(&irb);
        psd2.extend_from_slice(&0u32.to_be_bytes());
        psd2.extend_from_slice(&1u16.to_be_bytes()); // PackBits
        let rows = [
            packbits_literal(&[200, 100]), // R
            packbits_literal(&[50, 150]),  // G
            packbits_literal(&[10, 250]),  // B
            packbits_literal(&[255, 128]), // A
            packbits_literal(&[77, 88]),   // Roughness
        ];
        for r in &rows {
            psd2.extend_from_slice(&(r.len() as u16).to_be_bytes());
        }
        for r in &rows {
            psd2.extend_from_slice(r);
        }

        let meta2 = inspect_image_metadata(&psd2).unwrap();
        assert_eq!(meta2.format, "PSD");
        assert_eq!(meta2.extra_channels, vec!["Roughness"]);
        let dec2 = decode_image_bytes(&psd2).unwrap();
        assert_eq!(&dec2.rgba[..], &[200, 50, 10, 255, 100, 150, 250, 128]);
        assert_eq!(dec2.extra_channels.len(), 1);
        assert_eq!(dec2.extra_channels[0].name, "Roughness");
        assert_eq!(&dec2.extra_channels[0].data[..], &[77, 88]);
    }

    #[test]
    fn psd_cmyk_and_psb_v2_decode_cleanly() {
        // 1x1 CMYK inverted (255 = white/0% ink)
        let mut cmyk = Vec::new();
        cmyk.extend_from_slice(b"8BPS");
        cmyk.extend_from_slice(&1u16.to_be_bytes());
        cmyk.extend_from_slice(&[0u8; 6]);
        cmyk.extend_from_slice(&4u16.to_be_bytes());
        cmyk.extend_from_slice(&1u32.to_be_bytes());
        cmyk.extend_from_slice(&1u32.to_be_bytes());
        cmyk.extend_from_slice(&8u16.to_be_bytes());
        cmyk.extend_from_slice(&4u16.to_be_bytes()); // CMYK
        cmyk.extend_from_slice(&0u32.to_be_bytes());
        cmyk.extend_from_slice(&0u32.to_be_bytes());
        cmyk.extend_from_slice(&0u32.to_be_bytes());
        cmyk.extend_from_slice(&0u16.to_be_bytes());
        cmyk.extend_from_slice(&[255, 255, 255, 255]); // white
        let dec = decode_image_bytes(&cmyk).unwrap();
        assert_eq!(&dec.rgba[..], &[255, 255, 255, 255]);

        // 1x1 PSB v2 RGB
        let mut psb = Vec::new();
        psb.extend_from_slice(b"8BPS");
        psb.extend_from_slice(&2u16.to_be_bytes()); // v2
        psb.extend_from_slice(&[0u8; 6]);
        psb.extend_from_slice(&3u16.to_be_bytes());
        psb.extend_from_slice(&1u32.to_be_bytes());
        psb.extend_from_slice(&1u32.to_be_bytes());
        psb.extend_from_slice(&8u16.to_be_bytes());
        psb.extend_from_slice(&3u16.to_be_bytes());
        psb.extend_from_slice(&0u32.to_be_bytes());
        psb.extend_from_slice(&0u32.to_be_bytes());
        psb.extend_from_slice(&0u64.to_be_bytes()); // 8-byte layer len in PSB
        psb.extend_from_slice(&0u16.to_be_bytes());
        psb.extend_from_slice(&[12, 34, 56]);
        let meta = inspect_image_metadata(&psb).unwrap();
        assert_eq!(meta.format, "PSB");
        let dec_psb = decode_image_bytes(&psb).unwrap();
        assert_eq!(&dec_psb.rgba[..], &[12, 34, 56, 255]);
    }

    #[test]
    fn sgi_verbatim_and_rle_decode() {
        // 2x2 RGBA 8-bit verbatim (bottom-up)
        let mut sgi = vec![0u8; 512];
        sgi[0..2].copy_from_slice(&[0x01, 0xDA]);
        sgi[2] = 0;
        sgi[3] = 1;
        sgi[4..6].copy_from_slice(&3u16.to_be_bytes());
        sgi[6..8].copy_from_slice(&2u16.to_be_bytes());
        sgi[8..10].copy_from_slice(&2u16.to_be_bytes());
        sgi[10..12].copy_from_slice(&4u16.to_be_bytes());
        // Bottom row (y=0 in file -> y=1 in output), then top row (y=1 in file -> y=0)
        sgi.extend_from_slice(&[1, 2, 100, 101]); // R
        sgi.extend_from_slice(&[3, 4, 102, 103]); // G
        sgi.extend_from_slice(&[5, 6, 104, 105]); // B
        sgi.extend_from_slice(&[255, 200, 255, 128]); // A
        let meta = inspect_image_metadata(&sgi).unwrap();
        assert_eq!(meta.format, "SGI");
        assert_eq!(meta.dimensions, (2, 2));
        let dec = decode_image_bytes(&sgi).unwrap();
        // Top-left pixel is (100,102,104,255); bottom-left is (1,3,5,255)
        assert_eq!(&dec.rgba[0..4], &[100, 102, 104, 255]);
        assert_eq!(&dec.rgba[8..12], &[1, 3, 5, 255]);

        // 2x1 Gray 8-bit RLE
        let mut rle = vec![0u8; 512];
        rle[0..2].copy_from_slice(&[0x01, 0xDA]);
        rle[2] = 1;
        rle[3] = 1;
        rle[4..6].copy_from_slice(&2u16.to_be_bytes());
        rle[6..8].copy_from_slice(&2u16.to_be_bytes());
        rle[8..10].copy_from_slice(&1u16.to_be_bytes());
        rle[10..12].copy_from_slice(&1u16.to_be_bytes());
        let data_off = 512 + 8;
        let row_bytes = [0x82u8, 42, 84, 0x00];
        rle.extend_from_slice(&(data_off as u32).to_be_bytes());
        rle.extend_from_slice(&(row_bytes.len() as u32).to_be_bytes());
        rle.extend_from_slice(&row_bytes);
        let dec_rle = decode_image_bytes(&rle).unwrap();
        assert_eq!(&dec_rle.rgba[..], &[42, 42, 42, 255, 84, 84, 84, 255]);
    }

    #[test]
    fn dpx_and_cineon_decode() {
        // DPX BE 1x1 8-bit RGB
        let mut dpx = vec![0u8; 2048];
        dpx[0..4].copy_from_slice(b"SDPX");
        dpx[4..8].copy_from_slice(&2048u32.to_be_bytes());
        dpx[772..776].copy_from_slice(&1u32.to_be_bytes());
        dpx[776..780].copy_from_slice(&1u32.to_be_bytes());
        dpx[800] = 50; // RGB
        dpx[803] = 8; // 8-bit
        dpx.extend_from_slice(&[11, 22, 33]);
        let meta = inspect_image_metadata(&dpx).unwrap();
        assert_eq!(meta.format, "DPX");
        let dec = decode_image_bytes(&dpx).unwrap();
        assert_eq!(&dec.rgba[..], &[11, 22, 33, 255]);

        // DPX LE 1x1 10-bit Method A RGB
        let mut dpx10 = vec![0u8; 2048];
        dpx10[0..4].copy_from_slice(b"XPDS");
        dpx10[4..8].copy_from_slice(&2048u32.to_le_bytes());
        dpx10[772..776].copy_from_slice(&1u32.to_le_bytes());
        dpx10[776..780].copy_from_slice(&1u32.to_le_bytes());
        dpx10[800] = 50;
        dpx10[803] = 10;
        dpx10[804..806].copy_from_slice(&1u16.to_le_bytes()); // Method A
        let word = (512u32 << 22) | (256u32 << 12) | (128u32 << 2);
        dpx10.extend_from_slice(&word.to_le_bytes());
        let dec10 = decode_image_bytes(&dpx10).unwrap();
        assert_eq!(&dec10.rgba[..], &[128, 64, 32, 255]);

        // Cineon BE 1x1 10-bit RGB
        let mut cin = vec![0u8; 2048];
        cin[0..4].copy_from_slice(&[0x80, 0x2A, 0x5F, 0xD7]);
        cin[4..8].copy_from_slice(&2048u32.to_be_bytes());
        cin[200..204].copy_from_slice(&1u32.to_be_bytes());
        cin[204..208].copy_from_slice(&1u32.to_be_bytes());
        let word = (800u32 << 22) | (400u32 << 12) | (200u32 << 2);
        cin.extend_from_slice(&word.to_be_bytes());
        let meta_c = inspect_image_metadata(&cin).unwrap();
        assert_eq!(meta_c.format, "Cineon");
        let dec_c = decode_image_bytes(&cin).unwrap();
        assert_eq!(&dec_c.rgba[..], &[200, 100, 50, 255]);
    }

    #[test]
    fn pfm_and_dds_decode() {
        // PFM RGB LE 1x1
        let mut pfm = b"PF\n1 1\n-1.0\n".to_vec();
        pfm.extend_from_slice(&1.0f32.to_le_bytes());
        pfm.extend_from_slice(&0.5f32.to_le_bytes());
        pfm.extend_from_slice(&0.0f32.to_le_bytes());
        let meta_p = inspect_image_metadata(&pfm).unwrap();
        assert_eq!(meta_p.format, "PFM");
        assert!(meta_p.is_float);
        let dec_p = decode_image_bytes(&pfm).unwrap();
        assert_eq!(dec_p.rgba[0], 255);
        assert!((dec_p.rgba[1] as i32 - 128).abs() <= 1);
        assert_eq!(dec_p.rgba[2], 0);

        // DDS uncompressed BGRA8 1x1
        let mut dds = vec![0u8; 128];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&1u32.to_le_bytes());
        dds[16..20].copy_from_slice(&1u32.to_le_bytes());
        dds[80..84].copy_from_slice(&(0x40u32 | 0x1u32).to_le_bytes()); // RGB | ALPHA
        dds[88..92].copy_from_slice(&32u32.to_le_bytes());
        dds[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes()); // R
        dds[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes()); // G
        dds[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes()); // B
        dds[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes()); // A
        dds.extend_from_slice(&[10, 20, 30, 200]); // B, G, R, A
        let meta_d = inspect_image_metadata(&dds).unwrap();
        assert_eq!(meta_d.format, "DDS");
        let dec_d = decode_image_bytes(&dds).unwrap();
        assert_eq!(&dec_d.rgba[..], &[30, 20, 10, 200]);

        // Truncated PSD is rejected cleanly.
        let bad_psd = &b"8BPS\x00\x01\x00\x00\x00\x00\x00\x00\x00\x03\x00\x00\x00\x01\x00\x00\x00\x01\x00\x08\x00\x03"[..];
        assert!(decode_image_bytes(bad_psd).is_err());
    }
}
