//! Adobe/Resolve `.cube` 3D LUT parser, file-mtime cache, and Tetrahedral/Trilinear evaluators.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use duckx_core::{Lut3dParams, LutInterpolation};

use super::{
    LinearRgbaBuffer, STRIP_ROWS, blend_with_strength_mask, linear_to_srgb_f32, srgb_f32_to_linear,
};
use crate::decode::DecodedImage;

#[derive(Clone, Debug)]
struct CubeLut {
    size: usize,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
    /// Flattened `size^3` entries indexed by `(b * size + g) * size + r`.
    table: Vec<[f32; 3]>,
}

type LutCacheKey = (PathBuf, Option<SystemTime>, u64);

fn lut_cache() -> &'static Mutex<HashMap<LutCacheKey, Arc<CubeLut>>> {
    static CACHE: OnceLock<Mutex<HashMap<LutCacheKey, Arc<CubeLut>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn parse_cube(text: &str) -> Result<CubeLut, String> {
    let mut size: Option<usize> = None;
    let mut domain_min = [0.0f32; 3];
    let mut domain_max = [1.0f32; 3];
    let mut table = Vec::new();

    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(head) = parts.next() else {
            continue;
        };
        match head.to_ascii_uppercase().as_str() {
            "TITLE" => {}
            "LUT_3D_SIZE" => {
                let n: usize = parts
                    .next()
                    .ok_or_else(|| "Missing LUT_3D_SIZE value".to_string())?
                    .parse()
                    .map_err(|_| "Invalid LUT_3D_SIZE integer".to_string())?;
                if !(2..=129).contains(&n) {
                    return Err(format!("Unsupported LUT_3D_SIZE: {n} (expected 2..=129)"));
                }
                size = Some(n);
                table.reserve(n * n * n);
            }
            "LUT_1D_SIZE" => {
                return Err("1D .cube LUTs are not supported yet (expected LUT_3D_SIZE)".to_string());
            }
            "DOMAIN_MIN" | "DOMAIN_MAX" => {
                let vals: Vec<f32> = parts
                    .take(3)
                    .filter_map(|v| v.parse::<f32>().ok())
                    .collect();
                if vals.len() == 3 {
                    if head.eq_ignore_ascii_case("DOMAIN_MIN") {
                        domain_min = [vals[0], vals[1], vals[2]];
                    } else {
                        domain_max = [vals[0], vals[1], vals[2]];
                    }
                }
            }
            first => {
                if let Ok(r) = first.parse::<f32>()
                    && let (Some(g_s), Some(b_s)) = (parts.next(), parts.next())
                    && let (Ok(g), Ok(b)) = (g_s.parse::<f32>(), b_s.parse::<f32>())
                {
                    table.push([r, g, b]);
                }
            }
        }
    }

    let size = size.ok_or_else(|| "Missing LUT_3D_SIZE in .cube file".to_string())?;
    let expected = size * size * size;
    if table.len() != expected {
        return Err(format!(
            "Invalid .cube LUT: expected {expected} entries for size {size}, found {}",
            table.len()
        ));
    }

    Ok(CubeLut {
        size,
        domain_min,
        domain_max,
        table,
    })
}

fn load_cube_cached(path: &Path) -> Result<Arc<CubeLut>, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Cannot read LUT `{}`: {e}", path.display()))?;
    let key = (path.to_path_buf(), meta.modified().ok(), meta.len());
    {
        let cache = lut_cache()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(hit) = cache.get(&key) {
            return Ok(Arc::clone(hit));
        }
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed reading LUT `{}`: {e}", path.display()))?;
    let parsed = Arc::new(parse_cube(&text)?);
    let mut cache = lut_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if cache.len() >= 16 {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&parsed));
    Ok(parsed)
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl CubeLut {
    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.table[(b * self.size + g) * self.size + r]
    }

    fn sample(&self, rgb: [f32; 3], interp: LutInterpolation) -> [f32; 3] {
        let s = self.size;
        let max_i = (s - 1) as f32;
        let norm = |v: f32, c: usize| {
            let lo = self.domain_min[c];
            let hi = self.domain_max[c];
            ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0) * max_i
        };
        let rf = norm(rgb[0], 0);
        let gf = norm(rgb[1], 1);
        let bf = norm(rgb[2], 2);

        let r0 = (rf.floor() as usize).min(s - 1);
        let g0 = (gf.floor() as usize).min(s - 1);
        let b0 = (bf.floor() as usize).min(s - 1);
        let r1 = (r0 + 1).min(s - 1);
        let g1 = (g0 + 1).min(s - 1);
        let b1 = (b0 + 1).min(s - 1);
        let dr = rf - r0 as f32;
        let dg = gf - g0 as f32;
        let db = bf - b0 as f32;

        match interp {
            LutInterpolation::Trilinear => {
                let c000 = self.at(r0, g0, b0);
                let c100 = self.at(r1, g0, b0);
                let c010 = self.at(r0, g1, b0);
                let c110 = self.at(r1, g1, b0);
                let c001 = self.at(r0, g0, b1);
                let c101 = self.at(r1, g0, b1);
                let c011 = self.at(r0, g1, b1);
                let c111 = self.at(r1, g1, b1);
                let c00 = lerp3(c000, c100, dr);
                let c10 = lerp3(c010, c110, dr);
                let c01 = lerp3(c001, c101, dr);
                let c11 = lerp3(c011, c111, dr);
                let c0 = lerp3(c00, c10, dg);
                let c1 = lerp3(c01, c11, dg);
                lerp3(c0, c1, db)
            }
            LutInterpolation::Tetrahedral => {
                let c000 = self.at(r0, g0, b0);
                let c111 = self.at(r1, g1, b1);
                let mut out = [0.0f32; 3];
                if dr > dg {
                    if dg > db {
                        let c100 = self.at(r1, g0, b0);
                        let c110 = self.at(r1, g1, b0);
                        for i in 0..3 {
                            out[i] = c000[i] * (1.0 - dr)
                                + c100[i] * (dr - dg)
                                + c110[i] * (dg - db)
                                + c111[i] * db;
                        }
                    } else if dr > db {
                        let c100 = self.at(r1, g0, b0);
                        let c101 = self.at(r1, g0, b1);
                        for i in 0..3 {
                            out[i] = c000[i] * (1.0 - dr)
                                + c100[i] * (dr - db)
                                + c101[i] * (db - dg)
                                + c111[i] * dg;
                        }
                    } else {
                        let c001 = self.at(r0, g0, b1);
                        let c101 = self.at(r1, g0, b1);
                        for i in 0..3 {
                            out[i] = c000[i] * (1.0 - db)
                                + c001[i] * (db - dr)
                                + c101[i] * (dr - dg)
                                + c111[i] * dg;
                        }
                    }
                } else if db > dg {
                    let c001 = self.at(r0, g0, b1);
                    let c011 = self.at(r0, g1, b1);
                    for i in 0..3 {
                        out[i] = c000[i] * (1.0 - db)
                            + c001[i] * (db - dg)
                            + c011[i] * (dg - dr)
                            + c111[i] * dr;
                    }
                } else if db > dr {
                    let c010 = self.at(r0, g1, b0);
                    let c011 = self.at(r0, g1, b1);
                    for i in 0..3 {
                        out[i] = c000[i] * (1.0 - dg)
                            + c010[i] * (dg - db)
                            + c011[i] * (db - dr)
                            + c111[i] * dr;
                    }
                } else {
                    let c010 = self.at(r0, g1, b0);
                    let c110 = self.at(r1, g1, b0);
                    for i in 0..3 {
                        out[i] = c000[i] * (1.0 - dg)
                            + c010[i] * (dg - dr)
                            + c110[i] * (dr - db)
                            + c111[i] * db;
                    }
                }
                out
            }
        }
    }
}

pub(crate) fn apply_lut_3d(
    src: &LinearRgbaBuffer,
    p: &Lut3dParams,
    mask: Option<&DecodedImage>,
    cancel: &AtomicBool,
) -> Result<Option<LinearRgbaBuffer>, String> {
    let trimmed = p.path.trim();
    if trimmed.is_empty() || p.intensity <= 1e-4 {
        return Ok(Some(src.clone()));
    }
    let lut = load_cube_cached(Path::new(trimmed))?;
    let intensity = (p.intensity / 100.0).clamp(0.0, 1.0);
    let w = src.width;
    let h = src.height;
    let mut out = vec![0.0f32; src.rgba.len()];
    let mut y = 0u32;
    while y < h {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let y_end = (y + STRIP_ROWS).min(h);
        let start = (y as usize) * (w as usize) * 4;
        let end = (y_end as usize) * (w as usize) * 4;
        for (s, d) in src.rgba[start..end]
            .chunks_exact(4)
            .zip(out[start..end].chunks_exact_mut(4))
        {
            let sr = linear_to_srgb_f32(s[0].max(0.0));
            let sg = linear_to_srgb_f32(s[1].max(0.0));
            let sb = linear_to_srgb_f32(s[2].max(0.0));
            let mapped = lut.sample([sr, sg, sb], p.interpolation);
            let mr = sr * (1.0 - intensity) + mapped[0] * intensity;
            let mg = sg * (1.0 - intensity) + mapped[1] * intensity;
            let mb = sb * (1.0 - intensity) + mapped[2] * intensity;
            d[0] = srgb_f32_to_linear(mr.max(0.0));
            d[1] = srgb_f32_to_linear(mg.max(0.0));
            d[2] = srgb_f32_to_linear(mb.max(0.0));
            d[3] = s[3];
        }
        y = y_end;
    }

    if !blend_with_strength_mask(src, &mut out, p.strength, mask, cancel) {
        return Ok(None);
    }
    Ok(Some(LinearRgbaBuffer {
        width: w,
        height: h,
        rgba: Arc::from(out),
    }))
}
