//! Pure-Rust DBNet + CTC ONNX OCR pipeline running on `rten`.
//!
//! Supports two pinned Apache-2.0 lightweight model packs:
//! - **OpenThai 2.2 OCR Text** (`openthaiv2`): Thai + English (`det.onnx` + `rec.onnx`
//!   + `rec2.onnx` loopless-font fallback + `rec_dict.txt`).
//! - **PP-OCRv6 Tiny** (`ppocrv6`): 50 languages (EN, CJK, 46 Latin scripts; shares the
//!   byte-identical `det.onnx` + `rec.onnx` + `rec.yml`).
//!
//! Resolution order for each model file:
//! 1. Bundled next to the executable: `<exe_dir>/assets/models/ocr/<rel_path>`
//! 2. Bundled in the current working directory (dev): `assets/models/ocr/<rel_path>`
//! 3. User cache: `<AppPaths::models_dir()>/ocr/<rel_path>`
//! 4. One-time SHA256-verified HTTPS download into `<AppPaths::models_dir()>/ocr/<rel_path>`

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use duckx_core::AppPaths;
use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;
use sha2::{Digest, Sha256};

use crate::thai_norm;

const DET_LIMIT: f32 = 1280.0;
const DET_THRESH: f32 = 0.2;
const DET_BOX_THRESH: f32 = 0.4;
const DET_UNCLIP_RATIO: f32 = 1.4;
const DET_MIN_SIZE: f32 = 3.0;
const DET_MAX_CANDIDATES: usize = 3000;
const DET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const DET_STD: [f32; 3] = [0.229, 0.224, 0.225];

const REC_HEIGHT: u32 = 48;
const REC_MAX_WIDTH: u32 = 3200;

/// Metadata for a single pinned OCR model artifact.
#[derive(Debug, Clone, Copy)]
pub struct OcrFileSpec {
    pub rel_path: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

const FILE_SHARED_DET: OcrFileSpec = OcrFileSpec {
    rel_path: "shared/det.onnx",
    url: "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/det.onnx",
    sha256: "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8",
};

const FILE_OPENTHAI_REC: OcrFileSpec = OcrFileSpec {
    rel_path: "openthaiv2/rec.onnx",
    url: "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec.onnx",
    sha256: "82ec89533346faadcb30df96703dad2dd7521de65709e60d83fd9745b8968124",
};

const FILE_OPENTHAI_REC2: OcrFileSpec = OcrFileSpec {
    rel_path: "openthaiv2/rec2.onnx",
    url: "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec2.onnx",
    sha256: "6ec0f96f5ade665fc7eb33a9800ed055bc220870cbf963cf97c4750e64cd27ce",
};

const FILE_OPENTHAI_DICT: OcrFileSpec = OcrFileSpec {
    rel_path: "openthaiv2/rec_dict.txt",
    url: "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/rec_dict.txt",
    sha256: "259ef2636cec0eeae225ae9fd9a63fa9305285650c22d7ec34fe8a82b24c2f1a",
};

const FILE_OPENTHAI_NOTICE: OcrFileSpec = OcrFileSpec {
    rel_path: "openthaiv2/NOTICE",
    url: "https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127/resolve/main/NOTICE",
    sha256: "bf146b77496b7893d28a5900dc7286631c767429240b61ba04aa1d495a86168d",
};

const FILE_PPOCRV6_REC: OcrFileSpec = OcrFileSpec {
    rel_path: "ppocrv6/rec.onnx",
    url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx/resolve/main/inference.onnx",
    sha256: "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6",
};

const FILE_PPOCRV6_YML: OcrFileSpec = OcrFileSpec {
    rel_path: "ppocrv6/rec.yml",
    url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx/resolve/main/inference.yml",
    sha256: "66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1",
};

/// ONNX-backed lightweight OCR model pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnnxOcrPack {
    OpenThaiV2,
    PpOcrV6,
}

impl OnnxOcrPack {
    fn files(self) -> &'static [OcrFileSpec] {
        match self {
            Self::OpenThaiV2 => &[
                FILE_SHARED_DET,
                FILE_OPENTHAI_REC,
                FILE_OPENTHAI_REC2,
                FILE_OPENTHAI_DICT,
                FILE_OPENTHAI_NOTICE,
            ],
            Self::PpOcrV6 => &[FILE_SHARED_DET, FILE_PPOCRV6_REC, FILE_PPOCRV6_YML],
        }
    }
}

fn bundled_asset_path(rel_path: &str) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let p = dir.join("assets").join("models").join("ocr").join(rel_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let cwd_path = Path::new("assets")
        .join("models")
        .join("ocr")
        .join(rel_path);
    if cwd_path.is_file() {
        return Some(cwd_path);
    }
    None
}

fn user_cache_path(rel_path: &str) -> PathBuf {
    AppPaths::resolve().models_dir().join("ocr").join(rel_path)
}

/// Resolves an existing OCR model file path (bundled next to exe, CWD assets, or user cache).
pub fn resolve_ocr_asset_path(rel_path: &str) -> Option<PathBuf> {
    if let Some(p) = bundled_asset_path(rel_path) {
        return Some(p);
    }
    let cached = user_cache_path(rel_path);
    if cached.is_file() {
        return Some(cached);
    }
    None
}

/// Returns true if every file for `pack` is bundled in `assets/models/ocr/`.
pub fn is_pack_bundled(pack: OnnxOcrPack) -> bool {
    pack.files()
        .iter()
        .all(|spec| bundled_asset_path(spec.rel_path).is_some())
}

/// Returns true if every file for `pack` is available locally (bundled or cached).
pub fn is_pack_ready(pack: OnnxOcrPack) -> bool {
    pack.files()
        .iter()
        .all(|spec| resolve_ocr_asset_path(spec.rel_path).is_some())
}

fn download_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn ensure_ocr_file_blocking(spec: &OcrFileSpec) -> Result<PathBuf, String> {
    if let Some(existing) = resolve_ocr_asset_path(spec.rel_path) {
        return Ok(existing);
    }

    let _guard = download_lock()
        .lock()
        .map_err(|_| "OCR model download was interrupted".to_string())?;
    // Double-check after acquiring the lock.
    if let Some(existing) = resolve_ocr_asset_path(spec.rel_path) {
        return Ok(existing);
    }

    let dest = user_cache_path(spec.rel_path);
    let dir = dest.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|err| format!("Could not create OCR cache dir: {err}"))?;

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|err| format!("HTTP client error: {err}"))?;
    let response = client
        .get(spec.url)
        .send()
        .map_err(|err| format!("Failed to download {}: {err}", spec.rel_path))?;
    if !response.status().is_success() {
        return Err(format!(
            "Failed to download {}: HTTP {}",
            spec.rel_path,
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .map_err(|err| format!("Failed to read download {}: {err}", spec.rel_path))?;

    let actual_sha = sha256_hex(&bytes);
    if !actual_sha.eq_ignore_ascii_case(spec.sha256) {
        return Err(format!(
            "SHA-256 mismatch for {}: expected {}, got {}",
            spec.rel_path, spec.sha256, actual_sha
        ));
    }

    let part = dest.with_extension("part");
    fs::write(&part, &bytes).map_err(|err| format!("Failed to save {}: {err}", spec.rel_path))?;
    fs::rename(&part, &dest).map_err(|err| format!("Failed to save {}: {err}", spec.rel_path))?;
    Ok(dest)
}

fn model_cache() -> &'static Mutex<HashMap<PathBuf, Arc<Model>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Model>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_model_cached(path: &Path) -> Result<Arc<Model>, String> {
    let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Ok(guard) = model_cache().lock()
        && let Some(model) = guard.get(&key)
    {
        return Ok(Arc::clone(model));
    }
    let model = Arc::new(
        Model::load_file(&key)
            .map_err(|err| format!("Failed to load ONNX model `{}`: {err}", key.display()))?,
    );
    if let Ok(mut guard) = model_cache().lock() {
        guard.insert(key, Arc::clone(&model));
    }
    Ok(model)
}

/// Loads OpenThai's `rec_dict.txt`: CTC index `0` = blank, then each non-empty line, then trailing space.
fn load_rec_dict_txt(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read dict `{}`: {err}", path.display()))?;
    let mut chars = Vec::with_capacity(530);
    chars.push(String::new());
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if !line.is_empty() {
            chars.push(line.to_string());
        }
    }
    chars.push(" ".to_string());
    Ok(chars)
}

/// Loads PaddleX `inference.yml` `PostProcess.character_dict`:
/// CTC index `0` = blank, then dictionary chars, then trailing space.
fn load_rec_dict_yml(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read YAML dict `{}`: {err}", path.display()))?;
    parse_paddle_character_dict_yml(&text)
}

fn parse_paddle_character_dict_yml(text: &str) -> Result<Vec<String>, String> {
    let mut chars = Vec::new();
    chars.push(String::new());

    let mut in_post = false;
    let mut in_dict = false;

    for raw in text.split('\n') {
        let raw = raw.trim_end_matches('\r');
        if raw.starts_with("PostProcess:") {
            in_post = true;
            in_dict = false;
            continue;
        }
        if in_post && !raw.is_empty() && !raw.starts_with(' ') {
            break;
        }
        if !in_post {
            continue;
        }
        let trimmed = raw.trim();
        if trimmed.starts_with("character_dict:") {
            in_dict = true;
            continue;
        }
        if in_dict {
            if let Some(item) = raw.strip_prefix("  - ") {
                let unquoted = if item.len() >= 2 && item.starts_with('\'') && item.ends_with('\'')
                {
                    item[1..item.len() - 1].replace("''", "'")
                } else if item.len() >= 2 && item.starts_with('"') && item.ends_with('"') {
                    item[1..item.len() - 1]
                        .replace("\\\"", "\"")
                        .replace("\\\\", "\\")
                } else {
                    item.to_string()
                };
                chars.push(unquoted);
            } else if !trimmed.is_empty() {
                in_dict = false;
            }
        }
    }

    if chars.len() <= 1 {
        return Err("No `PostProcess.character_dict` entries found in YAML".to_string());
    }
    chars.push(" ".to_string());
    Ok(chars)
}

#[derive(Debug, Clone, Copy)]
struct TextBox {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl TextBox {
    fn width(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    fn height(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    fn center_y(self) -> f32 {
        (self.y0 + self.y1) as f32 * 0.5
    }
}

fn pad_image_white(src: &RgbImage, pad: u32) -> RgbImage {
    let w = src.width();
    let h = src.height();
    let mut out = RgbImage::from_pixel(w + pad * 2, h + pad * 2, Rgb([255, 255, 255]));
    imageops::overlay(&mut out, src, pad as i64, pad as i64);
    out
}

fn detect_text_boxes(det_model: &Model, src: &RgbImage) -> Result<Vec<TextBox>, String> {
    let w0 = src.width();
    let h0 = src.height();
    if w0 == 0 || h0 == 0 {
        return Ok(Vec::new());
    }

    let pad = ((0.05 * w0.min(h0) as f32).max(8.0)) as u32;
    let padded = pad_image_white(src, pad);
    let ph = padded.height();
    let pw = padded.width();

    let scale = (DET_LIMIT / ph.max(pw) as f32).min(4.0);
    let rh = (((ph as f32 * scale / 32.0).round() as u32) * 32).max(32);
    let rw = (((pw as f32 * scale / 32.0).round() as u32) * 32).max(32);
    let resized = imageops::resize(&padded, rw, rh, FilterType::Triangle);

    let rhu = rh as usize;
    let rwu = rw as usize;
    let mut input_data = vec![0.0f32; 3 * rhu * rwu];
    let plane = rhu * rwu;
    for y in 0..rhu {
        for x in 0..rwu {
            let p = resized.get_pixel(x as u32, y as u32);
            // Model expects BGR channel order normalized with ImageNet mean/std.
            let b = p[2] as f32 / 255.0;
            let g = p[1] as f32 / 255.0;
            let r = p[0] as f32 / 255.0;
            let idx = y * rwu + x;
            input_data[idx] = (b - DET_MEAN[0]) / DET_STD[0];
            input_data[plane + idx] = (g - DET_MEAN[1]) / DET_STD[1];
            input_data[2 * plane + idx] = (r - DET_MEAN[2]) / DET_STD[2];
        }
    }

    let input = NdTensor::from_data([1, 3, rhu, rwu], input_data);
    let output = det_model
        .run_one(input.view().into(), None)
        .map_err(|err| format!("Text detection inference failed: {err}"))?;
    let prob_tensor: NdTensor<f32, 4> = output
        .try_into()
        .map_err(|_| "Unexpected text detection output tensor shape".to_string())?;
    let out_h = prob_tensor.size(2);
    let out_w = prob_tensor.size(3);
    let prob_slice = prob_tensor.slice((0, 0, .., ..));
    let mut prob_buf = Vec::with_capacity(out_h * out_w);
    for y in 0..out_h {
        for x in 0..out_w {
            prob_buf.push(prob_slice[[y, x]]);
        }
    }

    let mut boxes = db_postprocess(&prob_buf, out_w, out_h, pw, ph, pad, w0, h0);
    if boxes.is_empty() && h0 <= 200 && (w0 as f32) >= 1.5 * (h0 as f32) {
        boxes.push(TextBox {
            x0: 0,
            y0: 0,
            x1: w0,
            y1: h0,
        });
    }
    Ok(boxes)
}

#[allow(clippy::too_many_arguments)]
fn db_postprocess(
    prob: &[f32],
    out_w: usize,
    out_h: usize,
    padded_w: u32,
    padded_h: u32,
    pad: u32,
    orig_w: u32,
    orig_h: u32,
) -> Vec<TextBox> {
    let mut visited = vec![false; out_w * out_h];
    let mut queue = VecDeque::new();
    let sx = padded_w as f32 / out_w as f32;
    let sy = padded_h as f32 / out_h as f32;
    let pad_f = pad as f32;
    let orig_wf = orig_w as f32;
    let orig_hf = orig_h as f32;
    let mut boxes = Vec::new();

    for sy_idx in 0..out_h {
        for sx_idx in 0..out_w {
            let start = sy_idx * out_w + sx_idx;
            if visited[start] || prob[start] <= DET_THRESH {
                continue;
            }
            if boxes.len() >= DET_MAX_CANDIDATES {
                break;
            }

            visited[start] = true;
            queue.clear();
            queue.push_back((sx_idx, sy_idx));

            let mut min_x = sx_idx;
            let mut max_x = sx_idx;
            let mut min_y = sy_idx;
            let mut max_y = sy_idx;
            let mut score_sum = 0.0f32;
            let mut count = 0u32;

            while let Some((cx, cy)) = queue.pop_front() {
                let p_idx = cy * out_w + cx;
                score_sum += prob[p_idx];
                count += 1;
                if cx < min_x {
                    min_x = cx;
                }
                if cx > max_x {
                    max_x = cx;
                }
                if cy < min_y {
                    min_y = cy;
                }
                if cy > max_y {
                    max_y = cy;
                }

                let y_lo = cy.saturating_sub(1);
                let y_hi = (cy + 1).min(out_h - 1);
                let x_lo = cx.saturating_sub(1);
                let x_hi = (cx + 1).min(out_w - 1);
                for ny in y_lo..=y_hi {
                    for nx in x_lo..=x_hi {
                        let n_idx = ny * out_w + nx;
                        if !visited[n_idx] && prob[n_idx] > DET_THRESH {
                            visited[n_idx] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }

            let bw = (max_x - min_x + 1) as f32;
            let bh = (max_y - min_y + 1) as f32;
            if bw.min(bh) < DET_MIN_SIZE {
                continue;
            }
            let score = score_sum / count.max(1) as f32;
            if score < DET_BOX_THRESH {
                continue;
            }

            // DB unclip offset: d = area * unclip_ratio / perimeter
            let area = bw * bh;
            let perimeter = 2.0 * (bw + bh);
            let d = (area * DET_UNCLIP_RATIO) / perimeter.max(1.0);
            let x0 = min_x as f32 - d;
            let mut y0 = min_y as f32 - d;
            let x1 = (max_x + 1) as f32 + d;
            let mut y1 = (max_y + 1) as f32 + d;

            // Extra vertical safety margin for short words so Thai tone marks aren't clipped.
            if bw < 3.0 * bh && bw >= bh {
                let extra_v = (0.12 * bh).max(1.0);
                y0 -= extra_v;
                y1 += extra_v;
            }

            let expanded_min = (x1 - x0).min(y1 - y0);
            if expanded_min < DET_MIN_SIZE + 2.0 {
                continue;
            }

            let ox0 = (x0 * sx - pad_f).clamp(0.0, orig_wf).floor() as u32;
            let oy0 = (y0 * sy - pad_f).clamp(0.0, orig_hf).floor() as u32;
            let ox1 = (x1 * sx - pad_f).clamp(0.0, orig_wf).ceil() as u32;
            let oy1 = (y1 * sy - pad_f).clamp(0.0, orig_hf).ceil() as u32;
            if ox1.saturating_sub(ox0) >= 2 && oy1.saturating_sub(oy0) >= 2 {
                boxes.push(TextBox {
                    x0: ox0,
                    y0: oy0,
                    x1: ox1,
                    y1: oy1,
                });
            }
        }
    }

    boxes
}

/// Groups boxes into visual rows top-to-bottom, each sorted left-to-right.
fn sort_reading_order(mut boxes: Vec<TextBox>) -> Vec<Vec<TextBox>> {
    if boxes.is_empty() {
        return Vec::new();
    }
    boxes.sort_by(|a, b| a.center_y().total_cmp(&b.center_y()));

    let mut rows: Vec<(f32, f32, Vec<TextBox>)> = Vec::new();
    for b in boxes {
        let cy = b.center_y();
        let bh = b.height().max(1) as f32;
        if let Some((row_cy, row_h, items)) = rows.last_mut()
            && (cy - *row_cy).abs() <= 0.5 * bh.min(*row_h)
        {
            let n = items.len() as f32;
            *row_cy = (*row_cy * n + cy) / (n + 1.0);
            *row_h = (*row_h * n + bh) / (n + 1.0);
            items.push(b);
            continue;
        }
        rows.push((cy, bh, vec![b]));
    }

    rows.into_iter()
        .map(|(_, _, mut items)| {
            items.sort_by_key(|b| b.x0);
            items
        })
        .collect()
}

fn median_u8(buf: &mut [u8]) -> u8 {
    let mid = buf.len() / 2;
    let (_, &mut val, _) = buf.select_nth_unstable(mid);
    val
}

/// Column-background flattening from OpenThai 2.2 (`_flatten`).
/// Turns colored/gradient/light-on-dark crops into crisp dark-text-on-white grayscale.
fn flatten_crop_gray(crop: &RgbImage) -> Vec<u8> {
    let w = crop.width() as usize;
    let h = crop.height() as usize;
    let mut g = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let p = crop.get_pixel(x as u32, y as u32);
            // BT.601 luminance matching OpenCV BGR2GRAY
            let lum = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
            g[y * w + x] = lum.clamp(0.0, 255.0).round() as u8;
        }
    }
    if w == 0 || h == 0 {
        return g;
    }

    let k = (h / 6).max(2).min(h);
    let mut col_samples = Vec::with_capacity(k * 2);
    let mut bg = vec![0u8; w];
    for x in 0..w {
        col_samples.clear();
        for y in 0..k {
            col_samples.push(g[y * w + x]);
        }
        for y in (h - k)..h {
            col_samples.push(g[y * w + x]);
        }
        bg[x] = median_u8(&mut col_samples);
    }

    // 1D horizontal median smoothing with window min(h | 1, 255).
    let win = (h | 1).clamp(3, 255);
    let half = win / 2;
    let mut bg_smooth = vec![0f32; w];
    let mut win_buf = Vec::with_capacity(win);
    for (x, slot) in bg_smooth.iter_mut().enumerate().take(w) {
        win_buf.clear();
        let lo = x.saturating_sub(half);
        let hi = (x + half + 1).min(w);
        win_buf.extend_from_slice(&bg[lo..hi]);
        *slot = median_u8(&mut win_buf) as f32;
    }

    let mut diff = vec![0u8; w * h];
    let mut hist = [0usize; 256];
    for y in 0..h {
        for x in 0..w {
            let d = (g[y * w + x] as f32 - bg_smooth[x]).abs().clamp(0.0, 255.0) as u8;
            diff[y * w + x] = d;
            hist[d as usize] += 1;
        }
    }

    let total = w * h;
    let target = (total as f32 * 0.98) as usize;
    let mut acc = 0usize;
    let mut p98 = 255usize;
    for (val, &cnt) in hist.iter().enumerate() {
        acc += cnt;
        if acc >= target {
            p98 = val;
            break;
        }
    }
    let hi = (p98 as f32).max(24.0);
    let scale = 255.0 / hi;
    diff.iter()
        .map(|&d| (255.0 - (d as f32 * scale).clamp(0.0, 255.0)) as u8)
        .collect()
}

fn build_rec_tensor(crop: &RgbImage, flatten: bool) -> (NdTensor<f32, 4>, u32) {
    let ch = crop.height().max(1);
    let cw = crop.width().max(1);
    let rw = ((REC_HEIGHT as f32 * cw as f32 / ch as f32).ceil() as u32).clamp(1, REC_MAX_WIDTH);
    let w_pad = rw.max(16);
    let resized = imageops::resize(crop, rw, REC_HEIGHT, FilterType::Triangle);

    let rhu = REC_HEIGHT as usize;
    let rwu = rw as usize;
    let wu = w_pad as usize;
    let plane = rhu * wu;
    // 0.0 represents mid-grey after (x / 255.0 - 0.5) / 0.5.
    let mut data = vec![0.0f32; 3 * plane];

    if flatten {
        let gray = flatten_crop_gray(&resized);
        for y in 0..rhu {
            for x in 0..rwu {
                let v = (gray[y * rwu + x] as f32 / 255.0 - 0.5) / 0.5;
                let idx = y * wu + x;
                data[idx] = v;
                data[plane + idx] = v;
                data[2 * plane + idx] = v;
            }
        }
    } else {
        for y in 0..rhu {
            for x in 0..rwu {
                let p = resized.get_pixel(x as u32, y as u32);
                // BGR order matching PaddleOCR training preprocessing.
                let b = (p[2] as f32 / 255.0 - 0.5) / 0.5;
                let g = (p[1] as f32 / 255.0 - 0.5) / 0.5;
                let r = (p[0] as f32 / 255.0 - 0.5) / 0.5;
                let idx = y * wu + x;
                data[idx] = b;
                data[plane + idx] = g;
                data[2 * plane + idx] = r;
            }
        }
    }

    (NdTensor::from_data([1, 3, rhu, wu], data), w_pad)
}

fn ctc_greedy_decode(
    model: &Model,
    input: &NdTensor<f32, 4>,
    dict: &[String],
) -> Result<(String, f32), String> {
    let output = model
        .run_one(input.view().into(), None)
        .map_err(|err| format!("Text recognition inference failed: {err}"))?;
    let probs: NdTensor<f32, 3> = output
        .try_into()
        .map_err(|_| "Unexpected text recognition output tensor shape".to_string())?;
    let timesteps = probs.size(1);
    let num_classes = probs.size(2);
    let mut prev_idx: Option<usize> = None;
    let mut text = String::new();
    let mut conf_sum = 0.0f32;
    let mut conf_count = 0u32;

    for t in 0..timesteps {
        let mut best_idx = 0usize;
        let mut best_prob = f32::NEG_INFINITY;
        for c in 0..num_classes {
            let p = probs[[0, t, c]];
            if p > best_prob {
                best_prob = p;
                best_idx = c;
            }
        }
        if best_idx != 0
            && prev_idx != Some(best_idx)
            && let Some(ch) = dict.get(best_idx)
        {
            text.push_str(ch);
            conf_sum += best_prob;
            conf_count += 1;
        }
        prev_idx = Some(best_idx);
    }

    let mean_conf = if conf_count > 0 {
        conf_sum / conf_count as f32
    } else {
        0.0
    };
    Ok((text, mean_conf))
}

fn mixed_thai_latin_count(text: &str) -> usize {
    let mut count = 0usize;
    for tok in text.split_whitespace() {
        let has_thai = tok.chars().any(|c| ('\u{0E01}'..='\u{0E4E}').contains(&c));
        if has_thai {
            count += tok.chars().filter(|c| c.is_ascii_alphabetic()).count();
        }
    }
    count
}

fn crop_text_box(src: &RgbImage, b: TextBox) -> RgbImage {
    let mut crop = imageops::crop_imm(src, b.x0, b.y0, b.width(), b.height()).to_image();
    if crop.width() > 0 && crop.height() as f32 / crop.width() as f32 >= 1.5 {
        crop = imageops::rotate270(&crop);
    }
    crop
}

/// Runs the selected ONNX OCR pack (`OpenThaiV2` or `PpOcrV6`) against encoded image bytes.
pub fn run_onnx_ocr_blocking(pack: OnnxOcrPack, bytes: &[u8]) -> Result<String, String> {
    let det_path = ensure_ocr_file_blocking(&FILE_SHARED_DET)?;
    let det_model = load_model_cached(&det_path)?;

    let (rec_model, rec2_model, dict, is_thai) = match pack {
        OnnxOcrPack::OpenThaiV2 => {
            let rec_path = ensure_ocr_file_blocking(&FILE_OPENTHAI_REC)?;
            let rec2_path = ensure_ocr_file_blocking(&FILE_OPENTHAI_REC2)?;
            let dict_path = ensure_ocr_file_blocking(&FILE_OPENTHAI_DICT)?;
            let _ = ensure_ocr_file_blocking(&FILE_OPENTHAI_NOTICE)?;
            let rec = load_model_cached(&rec_path)?;
            let rec2 = load_model_cached(&rec2_path)?;
            let dict = load_rec_dict_txt(&dict_path)?;
            (rec, Some(rec2), dict, true)
        }
        OnnxOcrPack::PpOcrV6 => {
            let rec_path = ensure_ocr_file_blocking(&FILE_PPOCRV6_REC)?;
            let yml_path = ensure_ocr_file_blocking(&FILE_PPOCRV6_YML)?;
            let rec = load_model_cached(&rec_path)?;
            let dict = load_rec_dict_yml(&yml_path)?;
            (rec, None, dict, false)
        }
    };

    let image = image::load_from_memory(bytes)
        .map_err(|err| format!("Failed to open image: {err}"))?
        .to_rgb8();

    let boxes = detect_text_boxes(&det_model, &image)?;
    let rows = sort_reading_order(boxes);
    let mut output_rows = Vec::with_capacity(rows.len());

    for row in rows {
        let mut parts = Vec::with_capacity(row.len());
        for b in row {
            let crop = crop_text_box(&image, b);
            let (input, _) = build_rec_tensor(&crop, is_thai);
            let (mut line_text, _conf) = ctc_greedy_decode(&rec_model, &input, &dict)?;

            if is_thai && let Some(ref rec2) = rec2_model {
                let mixed1 = mixed_thai_latin_count(&line_text);
                if mixed1 >= 1 {
                    let (alt_text, _alt_conf) = ctc_greedy_decode(rec2, &input, &dict)?;
                    if !alt_text.trim().is_empty() && mixed_thai_latin_count(&alt_text) < mixed1 {
                        line_text = alt_text;
                    }
                }
            }

            let cleaned = if is_thai {
                thai_norm::canonical(&line_text)
            } else {
                line_text.trim().to_string()
            };
            if !cleaned.is_empty() {
                parts.push(cleaned);
            }
        }
        if !parts.is_empty() {
            output_rows.push(parts.join(" "));
        }
    }

    Ok(output_rows.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paddle_yaml_character_dict() {
        let sample = "\
Global:
  model_name: PP-OCRv6_tiny_rec
PreProcess:
  transform_ops:
  - DecodeImage:
      img_mode: BGR
  - KeepKeys:
      keep_keys:
      - image
PostProcess:
  name: CTCLabelDecode
  character_dict:
  - '!'
  - ''''
  - '\"'
  - A
  - ก
NextSection:
  - ignored
";
        let dict = parse_paddle_character_dict_yml(sample).unwrap();
        assert_eq!(dict[0], "");
        assert_eq!(dict[1], "!");
        assert_eq!(dict[2], "'");
        assert_eq!(dict[3], "\"");
        assert_eq!(dict[4], "A");
        assert_eq!(dict[5], "ก");
        assert_eq!(dict[6], " ");
        assert_eq!(dict.len(), 7);
    }

    #[test]
    fn mixed_thai_latin_counts_only_mixed_tokens() {
        assert_eq!(mixed_thai_latin_count("ภาษาไทย English"), 0);
        assert_eq!(mixed_thai_latin_count("lละพลNSะทU"), 4);
    }

    #[test]
    fn reading_order_groups_rows_and_sorts_left_to_right() {
        let boxes = vec![
            TextBox {
                x0: 200,
                y0: 100,
                x1: 300,
                y1: 130,
            },
            TextBox {
                x0: 10,
                y0: 102,
                x1: 100,
                y1: 128,
            },
            TextBox {
                x0: 10,
                y0: 10,
                x1: 120,
                y1: 40,
            },
            TextBox {
                x0: 150,
                y0: 12,
                x1: 260,
                y1: 38,
            },
        ];
        let rows = sort_reading_order(boxes);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0].x0, 10);
        assert_eq!(rows[0][1].x0, 150);
        assert_eq!(rows[1][0].x0, 10);
        assert_eq!(rows[1][1].x0, 200);
    }

    #[test]
    fn db_postprocess_extracts_merged_box_above_threshold() {
        let w = 40;
        let h = 20;
        let mut prob = vec![0.0f32; w * h];
        for y in 6..14 {
            for x in 10..30 {
                prob[y * w + x] = 0.9;
            }
        }
        let boxes = db_postprocess(&prob, w, h, 80, 40, 4, 72, 32);
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].width() > 20);
        assert!(boxes[0].height() > 8);
    }

    #[test]
    fn verifies_real_dictionaries_when_fetched() {
        let dict_txt = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/models/ocr/openthaiv2/rec_dict.txt");
        if dict_txt.is_file() {
            let dict = load_rec_dict_txt(&dict_txt).unwrap();
            assert_eq!(dict.len(), 530);
        }
        let dict_yml =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models/ocr/ppocrv6/rec.yml");
        if dict_yml.is_file() {
            let dict = load_rec_dict_yml(&dict_yml).unwrap();
            assert_eq!(dict.len(), 6906);
        }
    }
}
