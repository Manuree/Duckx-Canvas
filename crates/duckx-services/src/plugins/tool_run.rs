//! Generic image-in / image-or-text-out runner for `duckx.Tool` add-on capabilities.
//!
//! Used by Desktop (`Upscale`, `Remove Background`, and every other add-on capability) and any
//! headless caller that needs to invoke a Python tool against an encoded image through the shared,
//! warm [`SharedPythonWorker`] instead of spawning a throwaway worker per call.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use super::manager::SharedPythonWorker;
use super::manifest::PluginError;
use super::worker::WorkerEvent;

/// Result of running a plugin tool on an image.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRunOutput {
    /// Encoded bytes of the first image output (`image`, `image_path`, `path`, or `result` key
    /// holding an existing file path).
    pub image: Option<Vec<u8>>,
    /// First text output (`text`, `message`, or a string `result`).
    pub text: Option<String>,
    /// Raw JSON outputs returned by the tool.
    pub outputs: serde_json::Value,
}

/// Normalizes a capability id so `remove_bg`, `Remove-BG`, and `remove-bg` compare equal.
pub fn normalize_capability(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

fn image_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else {
        "png"
    }
}

fn temp_input_path(ext: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "duckx-tool-input-{}-{nanos}.{ext}",
        std::process::id()
    ))
}

fn first_str<'a>(outputs: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    let obj = outputs.as_object()?;
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Splits raw tool outputs into an optional image file and optional text.
pub fn parse_tool_outputs(outputs: serde_json::Value) -> Result<ToolRunOutput, PluginError> {
    let mut image = None;
    if let Some(path) = first_str(&outputs, &["image", "image_path", "path", "result"])
        && Path::new(path).is_file()
    {
        image = Some(
            std::fs::read(path)
                .map_err(|e| PluginError::Io(format!("Failed reading tool output `{path}`: {e}")))?,
        );
    }
    let text = first_str(&outputs, &["text", "message", "result"])
        .filter(|s| !Path::new(s).is_file())
        .map(ToString::to_string);
    Ok(ToolRunOutput {
        image,
        text,
        outputs,
    })
}

/// Runs `tool_or_capability` on `image` (encoded PNG/JPEG/WebP/GIF bytes).
///
/// The image is written to a temp file and passed as both `image_path` and `image`; extra
/// `params` (for example `model`, `model_path`, `category`) are forwarded verbatim. Tool
/// callables only receive the keyword arguments they declare.
pub fn run_image_tool(
    worker: &SharedPythonWorker,
    tool_or_capability: &str,
    image: &[u8],
    params: serde_json::Value,
    cancel: Option<Arc<AtomicBool>>,
    on_event: impl FnMut(WorkerEvent),
) -> Result<ToolRunOutput, PluginError> {
    let tmp = temp_input_path(image_extension(image));
    std::fs::write(&tmp, image)?;
    let path = tmp.display().to_string();
    let inputs = serde_json::json!({ "image_path": path, "image": path });
    let res = worker.execute_tool(tool_or_capability, inputs, params, cancel, on_event);
    let _ = std::fs::remove_file(&tmp);
    parse_tool_outputs(res?)
}

/// Parses the return value of a `duckx.Object.render()` call into `(bytes, format)`.
///
/// Supports:
/// - `{"svg": "<svg ...>"}` → inline UTF-8 SVG bytes, format `"svg"`
/// - `{"svg_path": "..."}` → reads SVG file, format `"svg"`
/// - `{"image": "..."}` / `{"image_path": "..."}` / `{"path": "..."}` / `{"result": "..."}`
///   where the string points to an existing file (sniffing SVG or raster extension)
pub fn parse_object_render_output(
    outputs: &serde_json::Value,
) -> Result<(Vec<u8>, String), PluginError> {
    if let Some(svg) = first_str(outputs, &["svg"])
        && svg.trim_start().starts_with('<')
    {
        return Ok((svg.as_bytes().to_vec(), "svg".to_string()));
    }
    if let Some(svg_path) = first_str(outputs, &["svg_path"]) {
        let p = Path::new(svg_path);
        if p.is_file() {
            let bytes = std::fs::read(p)
                .map_err(|e| PluginError::Io(format!("Failed reading object SVG `{svg_path}`: {e}")))?;
            return Ok((bytes, "svg".to_string()));
        }
    }
    if let Some(path_str) = first_str(outputs, &["image", "image_path", "path", "result"]) {
        if path_str.trim_start().starts_with("<svg") {
            return Ok((path_str.as_bytes().to_vec(), "svg".to_string()));
        }
        let p = Path::new(path_str);
        if p.is_file() {
            let bytes = std::fs::read(p).map_err(|e| {
                PluginError::Io(format!("Failed reading object render output `{path_str}`: {e}"))
            })?;
            let is_svg = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
                || bytes
                    .windows(4)
                    .take(128)
                    .any(|w| w.eq_ignore_ascii_case(b"<svg"));
            let fmt = if is_svg {
                "svg"
            } else {
                image_extension(&bytes)
            };
            return Ok((bytes, fmt.to_string()));
        }
    }
    Err(PluginError::Worker(
        "duckx.Object.render() returned neither inline `svg` nor a readable image/SVG file path"
            .to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_aliases_normalize() {
        assert_eq!(normalize_capability(" Remove_BG "), "remove-bg");
        assert_eq!(normalize_capability("upscale"), "upscale");
    }

    #[test]
    fn extension_sniffing() {
        assert_eq!(image_extension(&[0xFF, 0xD8, 0xFF]), "jpg");
        assert_eq!(image_extension(b"GIF89a"), "gif");
        assert_eq!(image_extension(b"RIFFxxxxWEBPVP8 "), "webp");
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\n"), "png");
    }

    #[test]
    fn outputs_split_text_and_missing_image_path() {
        let out = parse_tool_outputs(serde_json::json!({ "message": "hi" })).unwrap();
        assert_eq!(out.text.as_deref(), Some("hi"));
        assert!(out.image.is_none());

        let missing = parse_tool_outputs(serde_json::json!({ "image": "Z:/nope/x.png" })).unwrap();
        assert!(missing.image.is_none());

        let dir = std::env::temp_dir().join(format!("duckx-tool-run-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("out.png");
        std::fs::write(&file, b"png-bytes").unwrap();
        let ok =
            parse_tool_outputs(serde_json::json!({ "image": file.display().to_string() })).unwrap();
        assert_eq!(ok.image.as_deref(), Some(&b"png-bytes"[..]));
        assert!(ok.text.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
