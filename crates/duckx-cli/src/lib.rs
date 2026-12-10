//! Headless CLI library for Duckx Canvas.
//!
//! Operates strictly on `.duckx` v2 packages via [`duckx_core`], [`duckx_render`],
//! and [`duckx_services`] without any GUI/GPUI runtime dependency.

use std::io::Read;
use std::path::{Path, PathBuf};

use duckx_core::{
    Command, Document, NodeKind, ObjectId, Payload, SaveOptions, Session, Vec2, load_duckx_package,
    save_duckx_to_path,
};
use duckx_render::{
    DocumentRasterOptions, EvalResolution, NodeEvalSnapshot, RasterFormat,
    discover_bundled_fonts_in, eval_snapshot_blocking, rasterize_document_objects,
};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InspectObject {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub x: i64,
    pub y: i64,
    pub meta_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InspectReport {
    pub objects: usize,
    pub nodes: usize,
    pub connections: usize,
    pub assets: usize,
    pub meta_keys: Vec<String>,
    pub items: Vec<InspectObject>,
}

pub fn usage() -> &'static str {
    "duckx-cli — headless Duckx Canvas tool (.duckx v2)

USAGE:
  duckx-cli inspect <file.duckx> [--json]
  duckx-cli export <file.duckx> --out <path.png|jpg|webp|bmp> [--keys k1,k2]
  duckx-cli render-node <file.duckx> [--sink <key-or-name>] --out <path.png|jpg|webp|bmp>
  duckx-cli exec <file.duckx> --commands <commands.json|-> [--out <out.duckx>]
  duckx-cli ocr <image-path>
  duckx-cli --help
"
}

/// Runs CLI arguments (excluding argv[0]) and returns stdout text on success.
pub fn run_args(args: &[String]) -> Result<String, String> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        return Ok(usage().to_string());
    }
    match args[0].as_str() {
        "inspect" => cmd_inspect(&args[1..]),
        "export" => cmd_export(&args[1..]),
        "render-node" => cmd_render_node(&args[1..]),
        "exec" => cmd_exec(&args[1..]),
        "ocr" => cmd_ocr(&args[1..]),
        other => Err(format!("Unknown subcommand `{other}`\n\n{}", usage())),
    }
}

fn format_from_path(path: &Path) -> Result<RasterFormat, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" => Ok(RasterFormat::Png),
        "jpg" | "jpeg" => Ok(RasterFormat::Jpeg),
        "webp" => Ok(RasterFormat::WebP),
        "bmp" => Ok(RasterFormat::Bmp),
        _ => Err(format!(
            "Unsupported output image format `{}` (expected png, jpg, webp, or bmp)",
            path.display()
        )),
    }
}

fn payload_kind_label(payload: &Payload) -> String {
    match payload {
        Payload::Path(_) => "path".to_string(),
        Payload::Image(_) => "image".to_string(),
        Payload::Svg(_) => "svg".to_string(),
        Payload::Text(_) => "text".to_string(),
        Payload::CodeBlock(_) => "code".to_string(),
        Payload::Markdown(_) => "markdown".to_string(),
        Payload::Bookmark(_) => "bookmark".to_string(),
        Payload::TodoList(_) => "todo".to_string(),
        Payload::ScheduledTasks(_) => "scheduled_tasks".to_string(),
        Payload::CopyFiles(_) => "copy_files".to_string(),
        Payload::AsciiArtboard(_) => "ascii_artboard".to_string(),
        Payload::ComicGrid(_) => "comic_grid".to_string(),
        Payload::Frame(_) => "frame".to_string(),
        Payload::Group(_) => "group".to_string(),
        Payload::Draw(_) => "draw".to_string(),
        Payload::Line(_) => "line".to_string(),
        Payload::Node(n) => format!("node:{}", n.kind().as_str()),
    }
}

pub fn build_inspect_report(doc: &Document) -> InspectReport {
    let mut nodes = 0usize;
    let mut items = Vec::new();
    for id in doc.stack_order() {
        let Some(obj) = doc.object(id) else {
            continue;
        };
        let Some(payload) = doc.object_payload(id) else {
            continue;
        };
        if matches!(payload, Payload::Node(_)) {
            nodes += 1;
        }
        items.push(InspectObject {
            key: obj.key().to_string(),
            name: obj.name().to_string(),
            kind: payload_kind_label(&payload),
            x: obj.transform().translation.x.round() as i64,
            y: obj.transform().translation.y.round() as i64,
            meta_keys: obj.meta().keys().cloned().collect(),
        });
    }
    InspectReport {
        objects: doc.object_count(),
        nodes,
        connections: doc.connection_count(),
        assets: doc.asset_count(),
        meta_keys: doc.meta().keys().cloned().collect(),
        items,
    }
}

fn cmd_inspect(args: &[String]) -> Result<String, String> {
    let mut path: Option<PathBuf> = None;
    let mut as_json = false;
    for arg in args {
        if arg == "--json" {
            as_json = true;
        } else if arg.starts_with('-') {
            return Err(format!("Unknown flag `{arg}` for `inspect`"));
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            return Err("Unexpected extra positional argument for `inspect`".to_string());
        }
    }
    let path = path.ok_or_else(|| "Missing <file.duckx> for `inspect`".to_string())?;
    let bytes =
        std::fs::read(&path).map_err(|e| format!("Failed to read `{}`: {e}", path.display()))?;
    let loaded = load_duckx_package(&bytes)
        .map_err(|e| format!("Failed to parse `{}`: {e}", path.display()))?;
    let report = build_inspect_report(&loaded.document);
    if as_json {
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
    } else {
        let mut out = format!(
            "objects: {}, nodes: {}, wires: {}, assets: {}\n",
            report.objects, report.nodes, report.connections, report.assets
        );
        for item in &report.items {
            out.push_str(&format!(
                "  [{}] {} ({}) @ ({}, {})\n",
                item.key, item.name, item.kind, item.x, item.y
            ));
        }
        Ok(out)
    }
}

fn discover_fonts_near_cwd() -> Vec<Vec<u8>> {
    let mut dirs = vec![PathBuf::from("assets/fonts")];
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.join("assets/fonts"));
    }
    for dir in dirs {
        if dir.is_dir() {
            let fonts = discover_bundled_fonts_in(&dir);
            if !fonts.is_empty() {
                return fonts;
            }
        }
    }
    Vec::new()
}

fn cmd_export(args: &[String]) -> Result<String, String> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--out`")?;
                out_path = Some(PathBuf::from(v));
            }
            "--keys" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--keys`")?;
                keys.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            arg if arg.starts_with('-') => {
                return Err(format!("Unknown flag `{arg}` for `export`"));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err("Unexpected extra positional argument for `export`".to_string());
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or("Missing <file.duckx> for `export`")?;
    let out_path = out_path.ok_or("Missing `--out <path>` for `export`")?;
    let format = format_from_path(&out_path)?;
    let bytes =
        std::fs::read(&input).map_err(|e| format!("Failed to read `{}`: {e}", input.display()))?;
    let loaded = load_duckx_package(&bytes)
        .map_err(|e| format!("Failed to parse `{}`: {e}", input.display()))?;

    let mut target_ids: Vec<ObjectId> = Vec::with_capacity(keys.len());
    for key in &keys {
        let id = loaded
            .document
            .object_by_key(key)
            .ok_or_else(|| format!("Object key `{key}` not found"))?;
        target_ids.push(id);
    }

    let extra_fonts = discover_fonts_near_cwd();
    let opts = DocumentRasterOptions {
        format,
        extra_fonts: &extra_fonts,
        ..DocumentRasterOptions::default()
    };
    let output = rasterize_document_objects(&loaded.document, &target_ids, &opts)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create `{}`: {e}", parent.display()))?;
    }
    std::fs::write(&out_path, &output.encoded_bytes)
        .map_err(|e| format!("Failed to write `{}`: {e}", out_path.display()))?;
    Ok(format!(
        "Exported {}x{} ({} bytes) to {}",
        output.pixel_width,
        output.pixel_height,
        output.encoded_bytes.len(),
        out_path.display()
    ))
}

fn find_sink(doc: &Document, selector: Option<&str>) -> Result<ObjectId, String> {
    if let Some(sel) = selector {
        if let Some(id) = doc.object_by_key(sel) {
            return Ok(id);
        }
        let by_name = doc.objects_by_name(sel);
        if let Some(&id) = by_name.first() {
            return Ok(id);
        }
        return Err(format!("No sink node matching `{sel}`"));
    }
    for id in doc.stack_order() {
        if let Some(Payload::Node(node)) = doc.object_payload(id)
            && node.kind() == NodeKind::ImageOutput
        {
            return Ok(id);
        }
    }
    Err("No ImageOutput sink node found in document".to_string())
}

fn cmd_render_node(args: &[String]) -> Result<String, String> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut sink: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--out`")?;
                out_path = Some(PathBuf::from(v));
            }
            "--sink" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--sink`")?;
                sink = Some(v.clone());
            }
            arg if arg.starts_with('-') => {
                return Err(format!("Unknown flag `{arg}` for `render-node`"));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(
                        "Unexpected extra positional argument for `render-node`".to_string()
                    );
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or("Missing <file.duckx> for `render-node`")?;
    let out_path = out_path.ok_or("Missing `--out <path>` for `render-node`")?;
    let format = format_from_path(&out_path)?;
    let bytes =
        std::fs::read(&input).map_err(|e| format!("Failed to read `{}`: {e}", input.display()))?;
    let loaded = load_duckx_package(&bytes)
        .map_err(|e| format!("Failed to parse `{}`: {e}", input.display()))?;
    let sink_id = find_sink(&loaded.document, sink.as_deref())?;
    let fonts = discover_fonts_near_cwd();
    let snapshot = NodeEvalSnapshot::capture_with_fonts(
        &loaded.document,
        sink_id,
        EvalResolution::Full,
        None,
        |_| None,
        &fonts,
    )
    .ok_or_else(|| "Selected node is not a valid ImageOutput sink".to_string())?;
    let decoded = eval_snapshot_blocking(&snapshot, None)?;
    let encoded = format.encode_rgba(decoded.width, decoded.height, &decoded.rgba)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create `{}`: {e}", parent.display()))?;
    }
    std::fs::write(&out_path, &encoded)
        .map_err(|e| format!("Failed to write `{}`: {e}", out_path.display()))?;
    Ok(format!(
        "Rendered sink {}x{} ({} bytes) to {}",
        decoded.width,
        decoded.height,
        encoded.len(),
        out_path.display()
    ))
}

fn cmd_exec(args: &[String]) -> Result<String, String> {
    let mut input: Option<PathBuf> = None;
    let mut commands_arg: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--commands" | "-c" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--commands`")?;
                commands_arg = Some(v.clone());
            }
            "--out" | "-o" => {
                i += 1;
                let v = args.get(i).ok_or("Missing value after `--out`")?;
                out_path = Some(PathBuf::from(v));
            }
            arg if arg.starts_with('-') => {
                return Err(format!("Unknown flag `{arg}` for `exec`"));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err("Unexpected extra positional argument for `exec`".to_string());
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or("Missing <file.duckx> for `exec`")?;
    let commands_arg = commands_arg.ok_or("Missing `--commands <path|->` for `exec`")?;
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let raw_json = if commands_arg == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("Failed to read stdin: {e}"))?;
        buf
    } else {
        std::fs::read_to_string(&commands_arg)
            .map_err(|e| format!("Failed to read `{commands_arg}`: {e}"))?
    };

    let commands: Vec<Command> = if raw_json.trim_start().starts_with('[') {
        serde_json::from_str(&raw_json).map_err(|e| format!("Invalid commands JSON array: {e}"))?
    } else {
        vec![serde_json::from_str(&raw_json).map_err(|e| format!("Invalid command JSON: {e}"))?]
    };

    let bytes =
        std::fs::read(&input).map_err(|e| format!("Failed to read `{}`: {e}", input.display()))?;
    let loaded = load_duckx_package(&bytes)
        .map_err(|e| format!("Failed to parse `{}`: {e}", input.display()))?;

    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);

    let mut results = Vec::with_capacity(commands.len());
    for cmd in commands {
        results.push(session.dispatch_command(cmd)?);
    }

    let options = SaveOptions {
        view: loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        }),
        selection: loaded.selection,
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    save_duckx_to_path(&out_path, session.document(), options)
        .map_err(|e| format!("Failed to save `{}`: {e}", out_path.display()))?;
    serde_json::to_string_pretty(&results).map_err(|e| e.to_string())
}

fn cmd_ocr(args: &[String]) -> Result<String, String> {
    let image_path = args
        .first()
        .ok_or_else(|| "Missing <image-path> for `ocr`".to_string())?;
    let bytes =
        std::fs::read(image_path).map_err(|e| format!("Failed to read `{image_path}`: {e}"))?;
    duckx_services::ocr::run_ocr_blocking(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{NodeParams, NodePayload, SocketKey, Transform2D, save_duckx};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("duckx_cli_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cli_inspect_exec_export_and_render_node_end_to_end() {
        let dir = temp_dir("e2e");
        let doc_path = dir.join("scene.duckx");
        let cmd_path = dir.join("cmds.json");
        let out_doc = dir.join("edited.duckx");
        let out_png = dir.join("export.png");
        let node_png = dir.join("node.png");

        let mut doc = Document::new();
        let rgb = doc
            .add_node(
                "RGB",
                NodePayload::from_params(
                    NodeParams::RgbColor {
                        r: 12.0,
                        g: 34.0,
                        b: 56.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        let sink = doc
            .add_node(
                "FinalOut",
                NodePayload::new(NodeKind::ImageOutput),
                Transform2D::IDENTITY,
                None,
            )
            .unwrap();
        doc.connect(rgb, SocketKey::IMAGE, sink, SocketKey::IMAGE)
            .unwrap();
        std::fs::write(&doc_path, save_duckx(&doc).unwrap()).unwrap();

        let inspect_json = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .expect("inspect");
        let parsed: serde_json::Value = serde_json::from_str(&inspect_json).unwrap();
        assert_eq!(parsed["objects"], 2);
        assert_eq!(parsed["nodes"], 2);
        assert_eq!(parsed["connections"], 1);

        std::fs::write(
            &cmd_path,
            r#"[{"cmd":"add_rect","name":"Panel","x":10,"y":10,"width":80,"height":40}]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
            "--out".into(),
            out_doc.display().to_string(),
        ])
        .expect("exec");

        run_args(&[
            "export".into(),
            out_doc.display().to_string(),
            "--out".into(),
            out_png.display().to_string(),
        ])
        .expect("export");
        assert!(std::fs::read(&out_png).unwrap().starts_with(b"\x89PNG"));

        run_args(&[
            "render-node".into(),
            out_doc.display().to_string(),
            "--sink".into(),
            "FinalOut".into(),
            "--out".into(),
            node_png.display().to_string(),
        ])
        .expect("render-node");
        assert!(std::fs::read(&node_png).unwrap().starts_with(b"\x89PNG"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
