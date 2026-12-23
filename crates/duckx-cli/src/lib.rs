//! Headless CLI library for Duckx Canvas.
//!
//! Operates on `.duckx` v3 packages (v2 files still open) via [`duckx_core`], [`duckx_render`],
//! and [`duckx_services`] without any GUI/GPUI runtime dependency.

#[cfg(feature = "render")]
mod image_cmd;
pub mod mcp;
mod schema_cmd;

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use duckx_core::{
    Aabb, Command, Document, FsPolicy, ImportSharedNodes, LintOptions, LoadedPackage, ObjectId,
    ObjectInspect, Payload, SaveOptions, Session, ShareEncodeOptions, Vec2, canonical_kind_name,
    decode_node_share_code, encode_nodes_share_code, flows_text, inspect_document, inspect_flows,
    inspect_object, lint_document, load_duckx_package, save_duckx_to_path,
};
#[cfg(feature = "render")]
use duckx_core::{NodeKind, NodeParams, OutputImageFormat, Rgba, is_frame};
#[cfg(feature = "render")]
use duckx_render::{
    CosmicTextMeasurer, DocumentRasterOptions, EvalResolution, NodeEvalSnapshot, RasterFormat,
    discover_bundled_fonts_in, eval_snapshot_blocking, rasterize_document_objects,
};
use serde::Serialize;

/// Machine-readable CLI error emitted when `--json` is used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: "usage",
            message: message.into(),
        }
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self {
            code: "io",
            message: message.into(),
        }
    }

    pub fn parse(message: impl Into<String>) -> Self {
        Self {
            code: "parse",
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "not_found",
            message: message.into(),
        }
    }

    pub fn exists(message: impl Into<String>) -> Self {
        Self {
            code: "exists",
            message: message.into(),
        }
    }

    pub fn exec(message: impl Into<String>) -> Self {
        Self {
            code: "exec",
            message: message.into(),
        }
    }

    pub fn render(message: impl Into<String>) -> Self {
        Self {
            code: "render",
            message: message.into(),
        }
    }

    pub fn ocr(message: impl Into<String>) -> Self {
        Self {
            code: "ocr",
            message: message.into(),
        }
    }

    pub fn unsupported_feature(message: impl Into<String>) -> Self {
        Self {
            code: "unsupported_feature",
            message: message.into(),
        }
    }

    pub fn lint(message: impl Into<String>) -> Self {
        Self {
            code: "lint",
            message: message.into(),
        }
    }

    pub fn sandbox(message: impl Into<String>) -> Self {
        Self {
            code: "sandbox",
            message: message.into(),
        }
    }

    /// Semantic process exit code:
    /// - `0`: success
    /// - `1`: runtime/io/exec/render/ocr/not_found/exists error
    /// - `2`: CLI usage or parse error
    /// - `3`: strict lint check failed
    /// - `4`: filesystem sandbox violation (`--no-fs` / `--allow-dir`)
    pub fn exit_code(&self) -> i32 {
        match self.code {
            "usage" | "parse" => 2,
            "lint" => 3,
            "sandbox" => 4,
            _ => 1,
        }
    }
}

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
    "duckx-cli — headless Duckx Canvas tool (.duckx v3)

USAGE:
  duckx-cli init <file.duckx> [--force] [--json]
  duckx-cli inspect <file.duckx> [--json] [--full]
  duckx-cli flows <file.duckx> [--text]
  duckx-cli lint <file.duckx> [--strict] [--no-overlap] [--no-overflow] [--json]
  duckx-cli get <file.duckx> (--keys k1,k2 | --names n1,n2 | <key>...) [--json]
  duckx-cli query <file.duckx> [--kind <k>] [--name <substr>] [--parent <key|root>] [--in-rect x,y,w,h] [--full] [--json]
  duckx-cli sockets [<file.duckx> (--key <key> | --name <name>) | --kind <kind>] [--json]
  duckx-cli schema [--kind <kind>] [--json]
  duckx-cli exec <file.duckx> --commands <commands.json|-> [--out <out.duckx>] [--create] [--dry-run] [--atomic] [--sync-metrics] [--critique] [--strict] [--render <path.png>] [--no-fs | --allow-dir <dir>] [--json]
  duckx-cli image <flip|crop> <file.duckx> --key <key> ... [--out <out.duckx>] [--json]
  duckx-cli export <file.duckx> --out <path.png|jpg|webp|bmp|tga|qoi|tif> [--out <path2>...] [--keys k1,k2] [--frame <key-or-name>] [--scale <f32>] [--padding <f32>] [--bg <hex|transparent>] [--allow-dir <dir>] [--json]
  duckx-cli render-node <file.duckx> [--sink <key-or-name>] --out <path.png|jpg|tif|exr|webp|bmp|tga|qoi|hdr|pnm> [--format <png|jpeg|tiff|exr|webp|bmp|tga|qoi|hdr|pnm>] [--json]
    A Noise node is add_node kind \"noise\". render-node evaluates it through an ImageOutput sink.
  duckx-cli share encode <file.duckx> [--keys k1,k2 | --all] [--keep-local-paths] [--json]
  duckx-cli share decode <code> [--json]
  duckx-cli share import <file.duckx> <code> [--x <f32>] [--y <f32>] [--out <out.duckx>] [--create] [--json]
  duckx-cli ocr <image-path> [--json]
  duckx-cli mcp [--file <file.duckx>] [--log <path.jsonl>] [--no-fs | --allow-dir <dir>]
  duckx-cli --help
"
}

/// Runs CLI arguments (excluding argv[0]) and returns stdout text on success.
pub fn run_args(args: &[String]) -> Result<String, String> {
    run_args_structured(args).map_err(|e| e.message)
}

/// Runs CLI arguments (excluding argv[0]) and returns structured [`CliError`] on failure.
pub fn run_args_structured(args: &[String]) -> Result<String, CliError> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        return Ok(usage().to_string());
    }
    match args[0].as_str() {
        "init" => cmd_init(&args[1..]),
        "inspect" => cmd_inspect(&args[1..]),
        "flows" => cmd_flows(&args[1..]),
        "lint" => cmd_lint(&args[1..]),
        "get" => cmd_get(&args[1..]),
        "query" => cmd_query(&args[1..]),
        "sockets" => schema_cmd::cmd_sockets(&args[1..]),
        "schema" => schema_cmd::cmd_schema(&args[1..]),
        "exec" => cmd_exec(&args[1..]),
        "image" => cmd_image_dispatch(&args[1..]),
        "export" => cmd_export(&args[1..]),
        "render-node" => cmd_render_node(&args[1..]),
        "share" => cmd_share(&args[1..]),
        "ocr" => cmd_ocr(&args[1..]),
        "mcp" => {
            let _ = mcp::parse_mcp_args(&args[1..])?;
            Err(CliError::usage(
                "`mcp` runs on interactive stdio; invoke the `duckx-cli mcp` binary command",
            ))
        }
        other => Err(CliError::usage(format!(
            "Unknown subcommand `{other}`\n\n{}",
            usage()
        ))),
    }
}

#[cfg(feature = "render")]
fn cmd_image_dispatch(args: &[String]) -> Result<String, CliError> {
    image_cmd::cmd_image(args)
}

#[cfg(not(feature = "render"))]
fn cmd_image_dispatch(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`image` requires the `render` feature on `duckx-cli`",
    ))
}

pub(crate) fn load_package_from_path(path: &Path) -> Result<LoadedPackage, CliError> {
    let bytes = std::fs::read(path)
        .map_err(|e| CliError::io(format!("Failed to read `{}`: {e}", path.display())))?;
    load_duckx_package(&bytes)
        .map_err(|e| CliError::parse(format!("Failed to parse `{}`: {e}", path.display())))
}

#[cfg(feature = "render")]
pub(crate) fn output_format_from_path(path: &Path) -> Result<OutputImageFormat, CliError> {
    if let Some(fmt) = OutputImageFormat::from_path(path) {
        return Ok(fmt);
    }
    Err(CliError::usage(format!(
        "Unsupported output image format `{}` (expected png, jpg, tif/tiff, exr, webp, bmp, tga, qoi, hdr, or pnm)",
        path.display()
    )))
}

#[cfg(feature = "render")]
pub(crate) fn format_from_path(path: &Path) -> Result<RasterFormat, CliError> {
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
        "tga" => Ok(RasterFormat::Tga),
        "qoi" => Ok(RasterFormat::Qoi),
        "tif" | "tiff" => Ok(RasterFormat::Tiff),
        _ => Err(CliError::usage(format!(
            "Unsupported output image format `{}` (expected png, jpg, webp, bmp, tga, qoi, or tif/tiff)",
            path.display()
        ))),
    }
}

fn payload_kind_label(payload: &Payload) -> String {
    match payload {
        Payload::Node(n) => format!("node:{}", n.kind().as_str()),
        other => duckx_core::payload_kind(other).to_string(),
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

fn cmd_init(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut force = false;
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--force" | "-f" => force = true,
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `init`")));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `init`",
                    ));
                }
            }
        }
    }
    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `init`"))?;
    if path.exists() && !force {
        return Err(CliError::exists(format!(
            "File `{}` already exists (pass `--force` to overwrite)",
            path.display()
        )));
    }
    let doc = Document::new();
    let options = SaveOptions {
        view: None,
        selection: Vec::new(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    save_duckx_to_path(&path, &doc, options)
        .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", path.display())))?;
    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "path": path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!("Initialized {}", path.display()))
    }
}

fn cmd_inspect(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut as_json = false;
    let mut full = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            "--full" => full = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{a}` for `inspect`"
                )));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `inspect`",
                    ));
                }
            }
        }
    }
    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `inspect`"))?;
    let loaded = load_package_from_path(&path)?;
    let report = inspect_document(&loaded.document, full);
    if as_json {
        let mut value = serde_json::to_value(&report).map_err(|e| CliError::parse(e.to_string()))?;
        if let Some(map) = value.as_object_mut() {
            map.insert(
                "recovery".into(),
                serde_json::to_value(&loaded.recovery).map_err(|e| CliError::parse(e.to_string()))?,
            );
        }
        serde_json::to_string_pretty(&value).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let mut out = format!(
            "objects: {}, nodes: {}, wires: {}, assets: {}\n",
            report.objects, report.nodes, report.connections, report.assets
        );
        for item in &report.items {
            let dims = match item.bounds {
                Some([x0, y0, x1, y1]) => format!(" [{:.0}x{:.0}]", x1 - x0, y1 - y0),
                None => String::new(),
            };
            out.push_str(&format!(
                "  [{}] {} ({}) @ ({:.0}, {:.0}){dims}\n",
                item.key, item.name, item.kind, item.transform.position[0], item.transform.position[1]
            ));
        }
        if let Some(summary) = loaded.recovery.summary() {
            out.push_str(&format!("recovery: {summary}\n"));
        }
        Ok(out)
    }
}

fn cmd_flows(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut as_text = false;
    for arg in args {
        match arg.as_str() {
            "--text" => as_text = true,
            "--json" => as_text = false,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `flows`")));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `flows`",
                    ));
                }
            }
        }
    }
    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `flows`"))?;
    let loaded = load_package_from_path(&path)?;
    let flows = inspect_flows(&loaded.document);
    if as_text {
        Ok(flows_text(&flows))
    } else {
        serde_json::to_string_pretty(&flows).map_err(|e| CliError::parse(e.to_string()))
    }
}

fn cmd_lint(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut strict = false;
    let mut as_json = false;
    let mut opts = LintOptions::default();

    for arg in args {
        match arg.as_str() {
            "--strict" => strict = true,
            "--no-overlap" => opts.check_sibling_overlap = false,
            "--no-overflow" => opts.check_frame_overflow = false,
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `lint`")));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `lint`",
                    ));
                }
            }
        }
    }

    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `lint`"))?;
    let loaded = load_package_from_path(&path)?;
    let report = lint_document(&loaded.document, &opts);
    let formatted = if as_json {
        serde_json::to_string_pretty(&report).map_err(|e| CliError::parse(e.to_string()))?
    } else {
        report.summary_text()
    };

    if strict && !report.findings.is_empty() {
        return Err(CliError::lint(formatted));
    }
    Ok(formatted)
}

fn cmd_get(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut positional_selectors: Vec<String> = Vec::new();
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--keys" | "--key" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--keys`"))?;
                keys.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            "--names" | "--name" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--names`"))?;
                names.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `get`")));
            }
            arg => {
                if path.is_none() {
                    path = Some(PathBuf::from(arg));
                } else {
                    positional_selectors.push(arg.to_string());
                }
            }
        }
        i += 1;
    }

    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `get`"))?;
    if keys.is_empty() && names.is_empty() && positional_selectors.is_empty() {
        return Err(CliError::usage(
            "Provide `--keys`, `--names`, or positional object keys for `get`",
        ));
    }
    let loaded = load_package_from_path(&path)?;
    let doc = &loaded.document;

    let mut seen = HashSet::new();
    let mut target_ids = Vec::new();
    let mut push_id = |id: ObjectId| {
        if seen.insert(id) {
            target_ids.push(id);
        }
    };

    for k in &keys {
        let id = doc
            .object_by_key(k)
            .ok_or_else(|| CliError::not_found(format!("Object key `{k}` not found")))?;
        push_id(id);
    }
    for n in &names {
        let matched = doc.objects_by_name(n);
        if matched.is_empty() {
            return Err(CliError::not_found(format!("No object named `{n}`")));
        }
        for id in matched {
            push_id(id);
        }
    }
    for sel in &positional_selectors {
        if let Some(id) = doc.object_by_key(sel) {
            push_id(id);
        } else {
            let matched = doc.objects_by_name(sel);
            if matched.is_empty() {
                return Err(CliError::not_found(format!(
                    "No object matching key or name `{sel}`"
                )));
            }
            for id in matched {
                push_id(id);
            }
        }
    }

    let items: Vec<ObjectInspect> = target_ids
        .into_iter()
        .filter_map(|id| inspect_object(doc, id, true))
        .collect();

    if as_json {
        serde_json::to_string_pretty(&items).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let mut out = String::new();
        for item in items {
            let data_json = item
                .data
                .as_ref()
                .and_then(|d| serde_json::to_string_pretty(d).ok())
                .unwrap_or_default();
            out.push_str(&format!(
                "[{}] {} ({}) @ ({:.1}, {:.1})\n{}\n",
                item.key,
                item.name,
                item.kind,
                item.transform.position[0],
                item.transform.position[1],
                data_json
            ));
        }
        Ok(out)
    }
}

fn parse_world_rect(raw: &str) -> Result<Aabb, CliError> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(CliError::usage(
            "`--in-rect` requires 4 comma-separated numbers: x,y,w,h",
        ));
    }
    let parse = |s: &str| -> Result<f32, CliError> {
        let v: f32 = s
            .parse()
            .map_err(|_| CliError::usage(format!("Invalid number `{s}` in `--in-rect`")))?;
        if !v.is_finite() {
            return Err(CliError::usage("`--in-rect` values must be finite"));
        }
        Ok(v)
    };
    let x = parse(parts[0])?;
    let y = parse(parts[1])?;
    let w = parse(parts[2])?;
    let h = parse(parts[3])?;
    if w < 0.0 || h < 0.0 {
        return Err(CliError::usage("`--in-rect` width and height must be >= 0"));
    }
    Ok(Aabb {
        min: Vec2::new(x, y),
        max: Vec2::new(x + w, y + h),
    })
}

pub(crate) fn matches_kind_filter(item_kind: &str, filter: &str) -> bool {
    let f = filter.trim();
    if item_kind == f {
        return true;
    }
    if f == "node" && item_kind.starts_with("node:") {
        return true;
    }
    let canon = canonical_kind_name(f);
    if item_kind == canon {
        return true;
    }
    if let Some(rest) = item_kind.strip_prefix("node:")
        && rest == f
    {
        return true;
    }
    false
}

fn cmd_query(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut kind_filter: Option<String> = None;
    let mut name_filter: Option<String> = None;
    let mut parent_filter: Option<String> = None;
    let mut in_rect: Option<Aabb> = None;
    let mut full = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--kind" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--kind`"))?;
                kind_filter = Some(v.clone());
            }
            "--name" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--name`"))?;
                name_filter = Some(v.to_ascii_lowercase());
            }
            "--parent" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--parent`"))?;
                parent_filter = Some(v.clone());
            }
            "--in-rect" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--in-rect`"))?;
                in_rect = Some(parse_world_rect(v)?);
            }
            "--full" => full = true,
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `query`")));
            }
            arg => {
                if path.is_none() {
                    path = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `query`",
                    ));
                }
            }
        }
        i += 1;
    }

    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `query`"))?;
    let loaded = load_package_from_path(&path)?;
    let doc = &loaded.document;

    let candidates = match in_rect {
        Some(rect) => doc.query_viewport(rect),
        None => doc.stack_order(),
    };

    let mut matched = Vec::new();
    for id in candidates {
        let Some(item) = inspect_object(doc, id, full) else {
            continue;
        };
        if let Some(kf) = &kind_filter
            && !matches_kind_filter(&item.kind, kf)
        {
            continue;
        }
        if let Some(nf) = &name_filter
            && !item.name.to_ascii_lowercase().contains(nf)
        {
            continue;
        }
        if let Some(pf) = &parent_filter {
            let ok = if matches!(pf.as_str(), "root" | "none") {
                item.parent_key.is_none()
            } else {
                item.parent_key.as_deref() == Some(pf.as_str())
            };
            if !ok {
                continue;
            }
        }
        matched.push(item);
    }

    if as_json {
        serde_json::to_string_pretty(&matched).map_err(|e| CliError::parse(e.to_string()))
    } else if matched.is_empty() {
        Ok("No matching objects\n".to_string())
    } else {
        let mut out = String::new();
        for item in matched {
            out.push_str(&format!(
                "  [{}] {} ({}) @ ({:.0}, {:.0})\n",
                item.key,
                item.name,
                item.kind,
                item.transform.position[0],
                item.transform.position[1]
            ));
        }
        Ok(out)
    }
}

#[cfg(feature = "render")]
pub(crate) fn discover_fonts_near_cwd() -> Vec<Vec<u8>> {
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

#[cfg(feature = "render")]
pub(crate) fn parse_hex_color(raw: &str) -> Result<Option<Rgba>, CliError> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("transparent") || s.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    let byte = |pair: &str| -> Result<f32, CliError> {
        u8::from_str_radix(pair, 16)
            .map(|b| b as f32 / 255.0)
            .map_err(|_| CliError::usage(format!("Invalid hex color `{raw}`")))
    };
    let nibble = |ch: &str| -> Result<f32, CliError> {
        u8::from_str_radix(ch, 16)
            .map(|n| (n * 17) as f32 / 255.0)
            .map_err(|_| CliError::usage(format!("Invalid hex color `{raw}`")))
    };
    let rgba = match hex.len() {
        3 => Rgba::new(nibble(&hex[0..1])?, nibble(&hex[1..2])?, nibble(&hex[2..3])?, 1.0),
        6 => Rgba::new(byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?, 1.0),
        8 => Rgba::new(
            byte(&hex[0..2])?,
            byte(&hex[2..4])?,
            byte(&hex[4..6])?,
            byte(&hex[6..8])?,
        ),
        _ => return Err(CliError::usage(format!("Invalid color `{raw}` (expected #RGB, #RRGGBB, #RRGGBBAA, or transparent)"))),
    };
    Ok(Some(rgba))
}

#[cfg(feature = "render")]
pub(crate) fn resolve_frame_selector(doc: &Document, selector: &str) -> Result<ObjectId, CliError> {
    if let Some(id) = doc.object_by_key(selector) {
        if is_frame(doc, id) {
            return Ok(id);
        }
        return Err(CliError::usage(format!("Object `{selector}` is not a Frame")));
    }
    for id in doc.objects_by_name(selector) {
        if is_frame(doc, id) {
            return Ok(id);
        }
    }
    Err(CliError::not_found(format!(
        "No Frame matching `{selector}`"
    )))
}

#[cfg(not(feature = "render"))]
fn cmd_export(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`export` requires the `render` feature on `duckx-cli`",
    ))
}

#[cfg(feature = "render")]
fn cmd_export(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut out_paths: Vec<PathBuf> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut frame_selector: Option<String> = None;
    let mut scale: Option<f32> = None;
    let mut padding: f32 = 0.0;
    let mut background: Option<Rgba> = None;
    let mut allow_dir: Option<PathBuf> = None;
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_paths.push(PathBuf::from(v));
            }
            "--allow-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--allow-dir`"))?;
                allow_dir = Some(PathBuf::from(v));
            }
            "--keys" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--keys`"))?;
                keys.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            "--frame" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--frame`"))?;
                frame_selector = Some(v.clone());
            }
            "--scale" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--scale`"))?;
                let parsed: f32 = v
                    .parse()
                    .map_err(|_| CliError::usage(format!("Invalid `--scale` value `{v}`")))?;
                if !parsed.is_finite() || parsed <= 0.0 {
                    return Err(CliError::usage("`--scale` must be positive and finite"));
                }
                scale = Some(parsed);
            }
            "--padding" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--padding`"))?;
                let parsed: f32 = v
                    .parse()
                    .map_err(|_| CliError::usage(format!("Invalid `--padding` value `{v}`")))?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err(CliError::usage("`--padding` must be >= 0 and finite"));
                }
                padding = parsed;
            }
            "--bg" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--bg`"))?;
                background = parse_hex_color(v)?;
            }
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `export`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `export`",
                    ));
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `export`"))?;
    if out_paths.is_empty() {
        return Err(CliError::usage("Missing `--out <path>` for `export`"));
    }
    if frame_selector.is_some() && !keys.is_empty() {
        return Err(CliError::usage("`--frame` and `--keys` are mutually exclusive"));
    }

    let fs_policy = match allow_dir {
        Some(dir) => FsPolicy::AllowDir(dir),
        None => FsPolicy::Unrestricted,
    };
    if matches!(fs_policy, FsPolicy::AllowDir(_)) {
        fs_policy.check_read(&input).map_err(CliError::sandbox)?;
    }

    let mut validated = Vec::with_capacity(out_paths.len());
    for out_path in &out_paths {
        let format = format_from_path(out_path)?;
        if matches!(fs_policy, FsPolicy::AllowDir(_)) {
            fs_policy.check_write(out_path).map_err(CliError::sandbox)?;
        }
        validated.push((out_path.clone(), format));
    }

    let loaded = load_package_from_path(&input)?;

    let mut target_ids: Vec<ObjectId> = Vec::with_capacity(keys.len());
    if let Some(sel) = &frame_selector {
        target_ids.push(resolve_frame_selector(&loaded.document, sel)?);
    } else {
        for key in &keys {
            let id = loaded
                .document
                .object_by_key(key)
                .ok_or_else(|| CliError::not_found(format!("Object key `{key}` not found")))?;
            target_ids.push(id);
        }
    }

    let extra_fonts = discover_fonts_near_cwd();
    let mut written = Vec::with_capacity(validated.len());
    for (out_path, format) in validated {
        let opts = DocumentRasterOptions {
            format,
            extra_fonts: &extra_fonts,
            scale,
            padding,
            background,
            include_cards_and_frames: true,
            ..DocumentRasterOptions::default()
        };
        let output = rasterize_document_objects(&loaded.document, &target_ids, &opts)
            .map_err(CliError::render)?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
            })?;
        }
        std::fs::write(&out_path, &output.encoded_bytes).map_err(|e| {
            CliError::io(format!("Failed to write `{}`: {e}", out_path.display()))
        })?;
        written.push((out_path, output));
    }

    if written.len() == 1 {
        let (out_path, output) = written.into_iter().next().expect("one output");
        if as_json {
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "width": output.pixel_width,
                "height": output.pixel_height,
                "bytes": output.encoded_bytes.len(),
                "out": out_path.display().to_string(),
            }))
            .map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(format!(
                "Exported {}x{} ({} bytes) to {}",
                output.pixel_width,
                output.pixel_height,
                output.encoded_bytes.len(),
                out_path.display()
            ))
        }
    } else if as_json {
        let outputs: Vec<serde_json::Value> = written
            .iter()
            .map(|(p, out)| {
                serde_json::json!({
                    "width": out.pixel_width,
                    "height": out.pixel_height,
                    "bytes": out.encoded_bytes.len(),
                    "out": p.display().to_string(),
                })
            })
            .collect();
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "outputs": outputs,
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        let lines: Vec<String> = written
            .iter()
            .map(|(p, out)| {
                format!(
                    "Exported {}x{} ({} bytes) to {}",
                    out.pixel_width,
                    out.pixel_height,
                    out.encoded_bytes.len(),
                    p.display()
                )
            })
            .collect();
        Ok(lines.join("\n"))
    }
}

#[cfg(feature = "render")]
pub(crate) fn find_sink(doc: &Document, selector: Option<&str>) -> Result<ObjectId, CliError> {
    if let Some(sel) = selector {
        if let Some(id) = doc.object_by_key(sel) {
            return Ok(id);
        }
        let by_name = doc.objects_by_name(sel);
        if let Some(&id) = by_name.first() {
            return Ok(id);
        }
        return Err(CliError::not_found(format!(
            "No sink node matching `{sel}`"
        )));
    }
    for id in doc.stack_order() {
        if let Some(Payload::Node(node)) = doc.object_payload(id)
            && node.kind() == NodeKind::ImageOutput
        {
            return Ok(id);
        }
    }
    Err(CliError::not_found(
        "No ImageOutput sink node found in document",
    ))
}

#[cfg(not(feature = "render"))]
fn cmd_render_node(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`render-node` requires the `render` feature on `duckx-cli`",
    ))
}

#[cfg(feature = "render")]
fn cmd_render_node(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut sink: Option<String> = None;
    let mut format_override: Option<OutputImageFormat> = None;
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--sink" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--sink`"))?;
                sink = Some(v.clone());
            }
            "--format" | "-f" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--format`"))?;
                format_override = Some(OutputImageFormat::parse(v).ok_or_else(|| {
                    CliError::usage(format!(
                        "Unsupported `--format` `{v}` (expected png, jpeg, tiff, exr, webp, bmp, tga, qoi, hdr, or pnm)"
                    ))
                })?);
            }
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `render-node`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `render-node`",
                    ));
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `render-node`"))?;
    let out_path =
        out_path.ok_or_else(|| CliError::usage("Missing `--out <path>` for `render-node`"))?;
    let loaded = load_package_from_path(&input)?;
    let sink_id = find_sink(&loaded.document, sink.as_deref())?;
    let sink_format = match loaded.document.object_payload(sink_id) {
        Some(Payload::Node(node)) => match &node.params {
            NodeParams::ImageOutput(settings) => settings.format,
            _ => OutputImageFormat::Png,
        },
        _ => OutputImageFormat::Png,
    };
    let format = match format_override {
        Some(fmt) => fmt,
        None if out_path.extension().is_some() => output_format_from_path(&out_path)?,
        None => sink_format,
    };
    let sink_key = loaded
        .document
        .object(sink_id)
        .map(|o| o.key().to_string())
        .unwrap_or_default();
    let fonts = discover_fonts_near_cwd();
    let snapshot = NodeEvalSnapshot::capture_with_fonts(
        &loaded.document,
        sink_id,
        EvalResolution::Full,
        None,
        |_| None,
        &fonts,
    )
    .ok_or_else(|| CliError::render("Selected node is not a valid ImageOutput sink"))?;
    let decoded = eval_snapshot_blocking(&snapshot, None).map_err(CliError::render)?;
    let encoded = duckx_render::encode_image(
        &decoded,
        format,
        &duckx_render::ImageEncodeOptions::default(),
    )
    .map_err(CliError::render)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
        })?;
    }
    std::fs::write(&out_path, &encoded).map_err(|e| {
        CliError::io(format!("Failed to write `{}`: {e}", out_path.display()))
    })?;
    let channels = decoded.channel_count();
    let has_alpha = decoded.has_transparency();
    let custom_channels = decoded.extra_channel_names();
    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "sink": sink_key,
            "format": format.as_str(),
            "width": decoded.width,
            "height": decoded.height,
            "channels": channels,
            "has_alpha": has_alpha,
            "custom_channels": custom_channels,
            "bytes": encoded.len(),
            "out": out_path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Rendered sink {}x{} {} ({} ch, {} bytes) to {}",
            decoded.width,
            decoded.height,
            format.label(),
            channels,
            encoded.len(),
            out_path.display()
        ))
    }
}

fn cmd_exec(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut commands_arg: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut create = false;
    let mut dry_run = false;
    let mut atomic = false;
    let mut sync_metrics = false;
    let mut critique = false;
    let mut strict = false;
    let mut no_fs = false;
    let mut allow_dir: Option<PathBuf> = None;
    let mut render_out: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--commands" | "-c" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--commands`"))?;
                commands_arg = Some(v.clone());
            }
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--allow-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--allow-dir`"))?;
                allow_dir = Some(PathBuf::from(v));
            }
            "--render" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--render`"))?;
                render_out = Some(PathBuf::from(v));
            }
            "--create" => create = true,
            "--dry-run" => dry_run = true,
            "--atomic" => atomic = true,
            "--sync-metrics" => sync_metrics = true,
            "--critique" => critique = true,
            "--strict" => strict = true,
            "--no-fs" => no_fs = true,
            "--json" => {}
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `exec`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `exec`",
                    ));
                }
            }
        }
        i += 1;
    }

    if no_fs && allow_dir.is_some() {
        return Err(CliError::usage(
            "`--no-fs` and `--allow-dir` are mutually exclusive",
        ));
    }

    #[cfg(not(feature = "render"))]
    if render_out.is_some() {
        return Err(CliError::unsupported_feature(
            "`--render` requires the `render` feature on `duckx-cli`",
        ));
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `exec`"))?;
    let commands_arg =
        commands_arg.ok_or_else(|| CliError::usage("Missing `--commands <path|->` for `exec`"))?;
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let fs_policy = if no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = allow_dir {
        FsPolicy::AllowDir(dir)
    } else {
        FsPolicy::Unrestricted
    };

    if matches!(fs_policy, FsPolicy::AllowDir(_)) {
        if commands_arg != "-" {
            fs_policy
                .check_read(Path::new(&commands_arg))
                .map_err(CliError::sandbox)?;
        }
        if !dry_run {
            fs_policy
                .check_write(&out_path)
                .map_err(CliError::sandbox)?;
        }
        if let Some(rp) = &render_out {
            fs_policy.check_write(rp).map_err(CliError::sandbox)?;
        }
    }

    let raw_json = if commands_arg == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| CliError::io(format!("Failed to read stdin: {e}")))?;
        buf
    } else {
        std::fs::read_to_string(&commands_arg)
            .map_err(|e| CliError::io(format!("Failed to read `{commands_arg}`: {e}")))?
    };

    let commands: Vec<Command> = if raw_json.trim_start().starts_with('[') {
        serde_json::from_str(&raw_json)
            .map_err(|e| CliError::parse(format!("Invalid commands JSON array: {e}")))?
    } else {
        vec![
            serde_json::from_str(&raw_json)
                .map_err(|e| CliError::parse(format!("Invalid command JSON: {e}")))?,
        ]
    };

    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    let saved_view = if create && !input.exists() {
        None
    } else {
        if matches!(fs_policy, FsPolicy::AllowDir(_)) {
            fs_policy.check_read(&input).map_err(CliError::sandbox)?;
        }
        let loaded = load_package_from_path(&input)?;
        session.replace_document(loaded.document);
        session.select_set(loaded.selection);
        loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        })
    };

    let map_exec_err = |err: String| {
        if err.contains("filesystem access disabled") || err.contains("escapes allowed directory") {
            CliError::sandbox(err)
        } else {
            CliError::exec(err)
        }
    };

    let results = if atomic {
        session
            .dispatch_batch_atomic_with_policy(commands, Some("cli".to_string()), &fs_policy)
            .map_err(map_exec_err)?
    } else {
        session
            .dispatch_batch_with_policy(commands, &fs_policy)
            .map_err(map_exec_err)?
    };

    if sync_metrics {
        #[cfg(feature = "render")]
        {
            let mut measurer = CosmicTextMeasurer::new("Google Sans", discover_fonts_near_cwd());
            let _ = session.sync_all_ascii_metrics(&mut measurer);
        }
        #[cfg(not(feature = "render"))]
        {
            return Err(CliError::unsupported_feature(
                "`--sync-metrics` requires the `render` feature on `duckx-cli`",
            ));
        }
    }

    let lint_report = if critique || strict {
        Some(lint_document(session.document(), &LintOptions::default()))
    } else {
        None
    };

    if strict
        && let Some(rep) = &lint_report
        && !rep.findings.is_empty()
    {
        return Err(CliError::lint(rep.summary_text()));
    }

    if !dry_run {
        let options = SaveOptions {
            view: saved_view,
            selection: session.selection().iter().collect(),
            app_name: Some("duckx-cli".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        save_duckx_to_path(&out_path, session.document(), options).map_err(|e| {
            CliError::io(format!("Failed to save `{}`: {e}", out_path.display()))
        })?;
    }

    #[allow(unused_mut)]
    let mut render_info: Option<serde_json::Value> = None;
    #[cfg(feature = "render")]
    if let Some(rp) = render_out {
        let format = format_from_path(&rp)?;
        let extra_fonts = discover_fonts_near_cwd();
        let opts = DocumentRasterOptions {
            format,
            extra_fonts: &extra_fonts,
            include_cards_and_frames: true,
            ..DocumentRasterOptions::default()
        };
        let output = rasterize_document_objects(session.document(), &[], &opts)
            .map_err(CliError::render)?;
        if let Some(parent) = rp.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
            })?;
        }
        std::fs::write(&rp, &output.encoded_bytes)
            .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", rp.display())))?;
        render_info = Some(serde_json::json!({
            "width": output.pixel_width,
            "height": output.pixel_height,
            "bytes": output.encoded_bytes.len(),
            "out": rp.display().to_string(),
        }));
    }

    if lint_report.is_none() && render_info.is_none() {
        serde_json::to_string_pretty(&results).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let mut payload = serde_json::json!({
            "ok": true,
            "results": results,
        });
        if let Some(rep) = lint_report {
            payload["lint"] = serde_json::to_value(rep).map_err(|e| CliError::parse(e.to_string()))?;
        }
        if let Some(ri) = render_info {
            payload["render"] = ri;
        }
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    }
}

#[cfg(not(feature = "ocr"))]
fn cmd_ocr(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`ocr` requires the `ocr` feature on `duckx-cli`",
    ))
}

fn cmd_share(args: &[String]) -> Result<String, CliError> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "Missing subcommand for `share` (expected `encode`, `decode`, or `import`)",
        ));
    };
    let rest = &args[1..];
    match sub {
        "encode" => cmd_share_encode(rest),
        "decode" => cmd_share_decode(rest),
        "import" => cmd_share_import(rest),
        other => Err(CliError::usage(format!(
            "Unknown `share` subcommand `{other}` (expected `encode`, `decode`, or `import`)"
        ))),
    }
}

fn cmd_share_encode(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut all_nodes = false;
    let mut keep_local_paths = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--keys" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--keys`"))?;
                for part in v.split(',') {
                    let trimmed = part.trim();
                    if !trimmed.is_empty() {
                        keys.push(trimmed.to_string());
                    }
                }
            }
            "--all" => all_nodes = true,
            "--keep-local-paths" => keep_local_paths = true,
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `share encode`"
                )));
            }
            arg => {
                if file.is_none() {
                    file = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `share encode`",
                    ));
                }
            }
        }
        i += 1;
    }

    if !keys.is_empty() && all_nodes {
        return Err(CliError::usage(
            "`--keys` and `--all` are mutually exclusive for `share encode`",
        ));
    }

    let file = file.ok_or_else(|| CliError::usage("Missing <file.duckx> for `share encode`"))?;
    let loaded = load_package_from_path(&file)?;

    let selection: Vec<ObjectId> = if keys.is_empty() {
        loaded
            .document
            .stack_order()
            .into_iter()
            .filter(|&id| matches!(loaded.document.object_payload(id), Some(Payload::Node(_))))
            .collect()
    } else {
        let mut out = Vec::with_capacity(keys.len());
        for k in &keys {
            let id = loaded
                .document
                .object_by_key(k)
                .ok_or_else(|| CliError::not_found(format!("Object key `{k}` not found")))?;
            out.push(id);
        }
        out
    };

    let output = encode_nodes_share_code(
        &loaded.document,
        &selection,
        ShareEncodeOptions { keep_local_paths },
    )
    .map_err(|e| CliError::exec(e.to_string()))?;

    if as_json {
        serde_json::to_string_pretty(&output).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(output.code)
    }
}

fn cmd_share_decode(args: &[String]) -> Result<String, CliError> {
    let mut code: Option<String> = None;
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{a}` for `share decode`"
                )));
            }
            a => {
                if code.is_none() {
                    code = Some(a.to_string());
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `share decode`",
                    ));
                }
            }
        }
    }

    let code = code.ok_or_else(|| CliError::usage("Missing <code> for `share decode`"))?;
    let graph = decode_node_share_code(&code).map_err(|e| CliError::parse(e.to_string()))?;
    let summary = shared_graph_summary_json(&graph);
    if as_json {
        serde_json::to_string_pretty(&summary).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let mut out = format!(
            "Share v{}: {} nodes, {} connections ({:.0}x{:.0})\n",
            graph.version,
            graph.nodes.len(),
            graph.connections.len(),
            graph.bounds_size.x,
            graph.bounds_size.y
        );
        for (idx, n) in graph.nodes.iter().enumerate() {
            out.push_str(&format!(
                "  [{idx}] {} (node:{}) at ({:.0}, {:.0})\n",
                n.name,
                n.payload.kind().as_str(),
                n.position.x,
                n.position.y
            ));
        }
        for c in &graph.connections {
            out.push_str(&format!(
                "  wire [{}].{} -> [{}].{}\n",
                c.from_node,
                c.from_socket.as_str(),
                c.to_node,
                c.to_socket.as_str()
            ));
        }
        Ok(out)
    }
}

pub(crate) fn shared_graph_summary_json(graph: &duckx_core::SharedNodeGraph) -> serde_json::Value {
    let nodes: Vec<serde_json::Value> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, n)| {
            serde_json::json!({
                "index": index,
                "name": n.name,
                "kind": n.payload.kind().as_str(),
                "x": n.position.x,
                "y": n.position.y,
                "parent": n.parent,
                "collapsed": n.payload.collapsed,
            })
        })
        .collect();
    let connections: Vec<serde_json::Value> = graph
        .connections
        .iter()
        .map(|c| {
            serde_json::json!({
                "from_node": c.from_node,
                "from_socket": c.from_socket.as_str(),
                "to_node": c.to_node,
                "to_socket": c.to_socket.as_str(),
            })
        })
        .collect();
    serde_json::json!({
        "version": graph.version,
        "node_count": graph.nodes.len(),
        "connection_count": graph.connections.len(),
        "bounds_size": { "x": graph.bounds_size.x, "y": graph.bounds_size.y },
        "nodes": nodes,
        "connections": connections,
    })
}

fn cmd_share_import(args: &[String]) -> Result<String, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut code: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut create = false;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--x" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--x`"))?;
                x = v
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| CliError::usage("Invalid finite number for `--x`"))?;
            }
            "--y" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--y`"))?;
                y = v
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| CliError::usage("Invalid finite number for `--y`"))?;
            }
            "--out" | "-o" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--create" => create = true,
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `share import`"
                )));
            }
            arg => {
                if input.is_none() {
                    input = Some(PathBuf::from(arg));
                } else if code.is_none() {
                    code = Some(arg.to_string());
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `share import`",
                    ));
                }
            }
        }
        i += 1;
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `share import`"))?;
    let code = code.ok_or_else(|| CliError::usage("Missing <code> for `share import`"))?;
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let graph = decode_node_share_code(&code).map_err(|e| CliError::parse(e.to_string()))?;
    let conn_count = graph.connections.len();

    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    let saved_view = if create && !input.exists() {
        None
    } else {
        let loaded = load_package_from_path(&input)?;
        session.replace_document(loaded.document);
        session.select_set(loaded.selection);
        loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        })
    };

    let inserted = match session.exec(ImportSharedNodes {
        graph,
        anchor_center: Vec2::new(x, y),
    }) {
        duckx_core::OpResult::Done(ids) => ids,
        duckx_core::OpResult::Rejected(r) => {
            return Err(CliError::exec(format!("share import rejected: {r:?}")));
        }
    };

    let keys: Vec<String> = inserted
        .iter()
        .filter_map(|&id| session.document().object(id).map(|o| o.key().to_string()))
        .collect();

    let options = SaveOptions {
        view: saved_view,
        selection: session.selection().iter().collect(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    save_duckx_to_path(&out_path, session.document(), options)
        .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", out_path.display())))?;

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "node_count": keys.len(),
            "connection_count": conn_count,
            "keys": keys,
            "out": out_path.display().to_string(),
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Imported {} nodes and {} connections into {}",
            keys.len(),
            conn_count,
            out_path.display()
        ))
    }
}

#[cfg(feature = "ocr")]
fn cmd_ocr(args: &[String]) -> Result<String, CliError> {
    let mut image_path: Option<PathBuf> = None;
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `ocr`")));
            }
            a => {
                if image_path.is_none() {
                    image_path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `ocr`",
                    ));
                }
            }
        }
    }
    let image_path =
        image_path.ok_or_else(|| CliError::usage("Missing <image-path> for `ocr`"))?;
    let bytes = std::fs::read(&image_path)
        .map_err(|e| CliError::io(format!("Failed to read `{}`: {e}", image_path.display())))?;
    let text = duckx_services::ocr::run_ocr_blocking(&bytes).map_err(CliError::ocr)?;
    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "text": text,
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "render")]
    use duckx_core::{NodeParams, NodePayload, SocketKey, Transform2D, save_duckx};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("duckx_cli_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cli_flows_lists_relationships_as_json_and_text() {
        let dir = temp_dir("flows");
        let doc_path = dir.join("flows.duckx");
        let cmd_path = dir.join("cmds.json");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                {"cmd":"add_text","name":"Login","text":"Login","as":"a"},
                {"cmd":"add_rect","name":"Shot","x":300,"width":200,"height":100,"as":"b"},
                {"cmd":"add_flow","from":{"key":"$a","anchor":"auto8"},"to":{"key":"$b","pointer":{"u":0.25,"v":0.5,"note":"Submit"}},"label":"calls"}
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
        ])
        .expect("exec flows");

        let json = run_args(&["flows".into(), doc_path.display().to_string()]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let flows = parsed.as_array().unwrap();
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0]["label"], "calls");
        assert_eq!(flows[0]["from"]["name"], "Login");
        assert_eq!(flows[0]["to"]["pointer"]["note"], "Submit");
        assert!(flows[0].get("data").is_none());

        let text = run_args(&[
            "flows".into(),
            doc_path.display().to_string(),
            "--text".into(),
        ])
        .unwrap();
        assert!(text.starts_with("flow "), "{text}");
        assert!(text.contains("\"Login\" (text)"), "{text}");
        assert!(text.contains("-->"), "{text}");
        assert!(text.contains("@(0.25,0.50) \"Submit\""), "{text}");
    }

    #[cfg(feature = "render")]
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
                    NodeParams::Color {
                        r: 12.0 / 255.0,
                        g: 34.0 / 255.0,
                        b: 56.0 / 255.0,
                        a: 1.0,
                        is_gradient: false,
                        gradient: duckx_core::BlankGradient::default(),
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
        assert_eq!(parsed["wires"].as_array().unwrap().len(), 1);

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

        let export_json = run_args(&[
            "export".into(),
            out_doc.display().to_string(),
            "--out".into(),
            out_png.display().to_string(),
            "--json".into(),
        ])
        .expect("export");
        let export_val: serde_json::Value = serde_json::from_str(&export_json).unwrap();
        assert_eq!(export_val["ok"], true);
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

    #[cfg(feature = "render")]
    #[test]
    fn cli_exec_supports_batch_ref_aliases_and_node_wiring() {
        let dir = temp_dir("batch_refs");
        let doc_path = dir.join("blank.duckx");
        let cmd_path = dir.join("batch.json");
        let out_doc = dir.join("wired.duckx");
        let out_png = dir.join("wired.png");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "Color", "kind": "color", "params": { "r": 0.784, "g": 0.314, "b": 0.157, "a": 1.0 }, "as": "rgb" },
                { "cmd": "add_node", "name": "Sink", "kind": "image_output", "as": "sink" },
                { "cmd": "connect_by_keys", "from_key": "$rgb", "from_socket": "image", "to_key": "$sink", "to_socket": "image" },
                { "cmd": "add_frame", "name": "Card", "x": 10.0, "y": 10.0, "width": 300.0, "height": 200.0, "as": "frame" },
                { "cmd": "add_rect", "name": "Box", "x": 30.0, "y": 30.0, "width": 80.0, "height": 50.0, "parent_key": "$frame", "as": "box" },
                { "cmd": "select_by_keys", "keys": ["$box"] }
            ]"#,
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
        .expect("exec batch refs");

        let loaded = load_duckx_package(&std::fs::read(&out_doc).unwrap()).unwrap();
        assert_eq!(loaded.document.object_count(), 4);
        assert_eq!(loaded.document.connection_count(), 1);
        assert_eq!(loaded.selection.len(), 1);

        run_args(&[
            "render-node".into(),
            out_doc.display().to_string(),
            "--sink".into(),
            "Sink".into(),
            "--out".into(),
            out_png.display().to_string(),
        ])
        .expect("render-node after cli exec");
        assert!(std::fs::read(&out_png).unwrap().starts_with(b"\x89PNG"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_renders_a_noise_node() {
        let dir = temp_dir("noise_node");
        let doc_path = dir.join("noise.duckx");
        let cmd_path = dir.join("noise.json");
        let out_doc = dir.join("noise-out.duckx");
        let out_png = dir.join("noise.png");
        let export_png = dir.join("card.png");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "Grain", "kind": "noise", "params": { "width": 8, "height": 8, "seed": 3, "scale": 3.0 }, "as": "noise" },
                { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
                { "cmd": "connect_by_keys", "from_key": "$noise", "from_socket": "image", "to_key": "$sink", "to_socket": "image" },
                { "cmd": "add_rect", "name": "Card", "x": 10.0, "y": 10.0, "width": 40.0, "height": 24.0 }
            ]"#,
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
        .expect("exec noise node");

        let inspect_json = run_args(&[
            "inspect".into(),
            out_doc.display().to_string(),
            "--json".into(),
        ])
        .expect("inspect noise document");
        let inspect: serde_json::Value = serde_json::from_str(&inspect_json).unwrap();
        assert_eq!(inspect["nodes"], 2);
        assert_eq!(inspect["connections"], 1);

        let schema = run_args(&["schema".into(), "--json".into()]).expect("schema");
        assert!(schema.contains("\"kind\": \"noise\""));
        assert!(schema.contains("kind \\\"noise\\\""));

        let help = run_args(&["--help".into()]).expect("help");
        assert!(help.contains("kind \"noise\""));

        let rendered = run_args(&[
            "render-node".into(),
            out_doc.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_png.display().to_string(),
            "--json".into(),
        ])
        .expect("render noise node");
        let rendered: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(rendered["ok"], true);
        assert_eq!(rendered["width"], 8);
        assert_eq!(rendered["height"], 8);
        assert!(std::fs::read(&out_png).unwrap().starts_with(b"\x89PNG"));

        let exported = run_args(&[
            "export".into(),
            out_doc.display().to_string(),
            "--out".into(),
            export_png.display().to_string(),
            "--json".into(),
        ])
        .expect("export document that contains a noise node");
        let exported: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(exported["ok"], true);
        assert!(std::fs::read(&export_png).unwrap().starts_with(b"\x89PNG"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_tiles_a_noise_node() {
        let dir = temp_dir("tile_noise_node");
        let doc_path = dir.join("tile.duckx");
        let cmd_path = dir.join("tile.json");
        let out_doc = dir.join("tile-out.duckx");
        let out_png = dir.join("tiled.png");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "Grain", "kind": "noise", "params": { "width": 128, "height": 128, "tileable": true, "seed": 7, "scale": 4.0 }, "as": "noise" },
                { "cmd": "add_node", "name": "Tile", "kind": "tile", "params": { "size_mode": "expand", "columns": 5, "rows": 5, "mirror_x": false, "mirror_y": false, "offset_x": 0.0, "offset_y": 0.0 }, "as": "tile" },
                { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
                { "cmd": "connect_by_keys", "from_key": "$noise", "from_socket": "image", "to_key": "$tile", "to_socket": "image" },
                { "cmd": "connect_by_keys", "from_key": "$tile", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
            ]"#,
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
        .expect("exec tile node graph");

        let schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:tile".into(),
            "--json".into(),
        ])
        .expect("schema node:tile");
        assert!(schema.contains("\"kind\": \"tile\""));

        let rendered = run_args(&[
            "render-node".into(),
            out_doc.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_png.display().to_string(),
            "--json".into(),
        ])
        .expect("render tiled noise node");
        let rendered: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(rendered["ok"], true);
        assert_eq!(rendered["width"], 640);
        assert_eq!(rendered["height"], 640);
        assert!(std::fs::read(&out_png).unwrap().starts_with(b"\x89PNG"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_supports_tiff_exr_jpeg_and_reports_channels() {
        let dir = temp_dir("render_node_formats");
        let doc_path = dir.join("channels.duckx");
        let cmd_path = dir.join("graph.json");
        let out_tif = dir.join("packed.tif");
        let out_exr = dir.join("packed.exr");
        let out_jpg = dir.join("packed.jpg");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "Color", "kind": "color", "params": { "r": 0.824, "g": 0.471, "b": 0.157, "a": 1.0 }, "as": "rgb" },
                { "cmd": "add_node", "name": "Mask", "kind": "color", "params": { "r": 0.376, "g": 0.376, "b": 0.376, "a": 1.0 }, "as": "mask" },
                {
                    "cmd": "add_node",
                    "name": "Pack",
                    "kind": "channels",
                    "params": { "mode": "combine", "custom_channels": ["Roughness"] },
                    "as": "pack"
                },
                {
                    "cmd": "add_node",
                    "name": "Out",
                    "kind": "image_output",
                    "output": { "format": "tiff" },
                    "as": "sink"
                },
                { "cmd": "connect_by_keys", "from_key": "$rgb", "from_socket": "image", "to_key": "$pack", "to_socket": "rgb" },
                { "cmd": "connect_by_keys", "from_key": "$mask", "from_socket": "image", "to_key": "$pack", "to_socket": "custom_0" },
                { "cmd": "connect_by_keys", "from_key": "$pack", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
            ]"#,
        )
        .unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();

        let tif_json = run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_tif.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let tif_val: serde_json::Value = serde_json::from_str(&tif_json).unwrap();
        assert_eq!(tif_val["format"], "tiff");
        assert_eq!(tif_val["channels"], 4);
        assert_eq!(tif_val["has_alpha"], false);
        assert_eq!(tif_val["custom_channels"], serde_json::json!(["Roughness"]));
        let decoded_tif = duckx_render::decode_image_bytes(&std::fs::read(&out_tif).unwrap()).unwrap();
        assert_eq!(decoded_tif.extra_channels.len(), 1);
        assert_eq!(decoded_tif.extra_channels[0].name, "Roughness");

        let exr_json = run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_exr.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let exr_val: serde_json::Value = serde_json::from_str(&exr_json).unwrap();
        assert_eq!(exr_val["format"], "exr");
        let decoded_exr = duckx_render::decode_image_bytes(&std::fs::read(&out_exr).unwrap()).unwrap();
        assert_eq!(decoded_exr.extra_channels.len(), 1);
        assert_eq!(decoded_exr.extra_channels[0].name, "Roughness");

        let jpg_json = run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--format".into(),
            "jpeg".into(),
            "--out".into(),
            out_jpg.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let jpg_val: serde_json::Value = serde_json::from_str(&jpg_json).unwrap();
        assert_eq!(jpg_val["format"], "jpeg");
        assert!(std::fs::read(&out_jpg).unwrap().starts_with(&[0xFF, 0xD8, 0xFF]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_init_get_query_sockets_schema_dry_run_and_sync_metrics() {
        let dir = temp_dir("ai_cmds");
        let doc_path = dir.join("fresh.duckx");
        let cmd_path = dir.join("setup.json");
        let bad_cmd_path = dir.join("bad.json");

        // init + --force guard
        let init_out = run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&init_out).unwrap()["ok"],
            true
        );
        let err = run_args_structured(&["init".into(), doc_path.display().to_string()]).unwrap_err();
        assert_eq!(err.code, "exists");

        // exec --create --dry-run does not create missing file
        let ghost_path = dir.join("ghost.duckx");
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_frame", "name": "F", "x": 0.0, "y": 0.0, "width": 500.0, "height": 400.0, "as": "f" },
                { "cmd": "add_text", "name": "Title", "text": "Hello", "x": 20.0, "y": 20.0, "parent_key": "$f", "as": "t" },
                { "cmd": "add_object", "name": "Board", "kind": "ascii_artboard", "x": 400.0, "y": 20.0, "as": "a" }
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            ghost_path.display().to_string(),
            "--create".into(),
            "--dry-run".into(),
            "--commands".into(),
            cmd_path.display().to_string(),
        ])
        .unwrap();
        assert!(!ghost_path.exists());

        // exec --atomic onto doc_path (plus --sync-metrics when render feature is enabled)
        #[allow(unused_mut)]
        let mut exec_args = vec![
            "exec".into(),
            doc_path.display().to_string(),
            "--atomic".into(),
            "--commands".into(),
            cmd_path.display().to_string(),
        ];
        #[cfg(feature = "render")]
        exec_args.push("--sync-metrics".into());
        let exec_res = run_args(&exec_args).unwrap();
        let results: Vec<serde_json::Value> = serde_json::from_str(&exec_res).unwrap();
        let title_key = results[1]["key"].as_str().unwrap().to_string();
        let frame_key = results[0]["key"].as_str().unwrap().to_string();

        // get
        let got = run_args(&[
            "get".into(),
            doc_path.display().to_string(),
            "--keys".into(),
            title_key.clone(),
            "--json".into(),
        ])
        .unwrap();
        let got_arr: Vec<serde_json::Value> = serde_json::from_str(&got).unwrap();
        assert_eq!(got_arr.len(), 1);
        assert_eq!(got_arr[0]["data"]["content"], "Hello");

        // query by parent & in-rect
        let q_parent = run_args(&[
            "query".into(),
            doc_path.display().to_string(),
            "--parent".into(),
            frame_key,
            "--json".into(),
        ])
        .unwrap();
        let q_arr: Vec<serde_json::Value> = serde_json::from_str(&q_parent).unwrap();
        assert_eq!(q_arr.len(), 1);
        assert_eq!(q_arr[0]["key"], title_key);

        let q_rect = run_args(&[
            "query".into(),
            doc_path.display().to_string(),
            "--in-rect".into(),
            "380,0,400,400".into(),
            "--kind".into(),
            "ascii_artboard".into(),
            "--json".into(),
        ])
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<serde_json::Value>>(&q_rect)
                .unwrap()
                .len(),
            1
        );

        // sockets & schema
        let socks = run_args(&[
            "sockets".into(),
            "--kind".into(),
            "image".into(),
            "--json".into(),
        ])
        .unwrap();
        assert!(
            serde_json::from_str::<Vec<serde_json::Value>>(&socks)
                .unwrap()
                .iter()
                .any(|s| s["key"] == "image")
        );

        let full_schema = run_args(&["schema".into()]).unwrap();
        let schema_val: serde_json::Value = serde_json::from_str(&full_schema).unwrap();
        assert_eq!(schema_val["payload_kinds"].as_array().unwrap().len(), 20);
        assert!(schema_val["commands"].as_array().unwrap().len() >= 45);

        let kind_schema = run_args(&["schema".into(), "--kind".into(), "node:levels".into()]).unwrap();
        let ks_val: serde_json::Value = serde_json::from_str(&kind_schema).unwrap();
        assert_eq!(ks_val["default_data"]["kind"], "levels");

        let blend_schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:blending_effect".into(),
        ])
        .unwrap();
        let bs_val: serde_json::Value = serde_json::from_str(&blend_schema).unwrap();
        let bs_modes = bs_val["blend_modes"].as_array().unwrap();
        assert_eq!(bs_modes.len(), duckx_core::BlendMode::ALL.len());
        assert_eq!(
            schema_val["blend_modes"].as_array().unwrap().len(),
            duckx_core::BlendMode::ALL.len()
        );

        // atomic failure returns structured exec error and leaves doc intact
        std::fs::write(
            &bad_cmd_path,
            r#"[{"cmd":"delete_by_keys","keys":["missing"]}]"#,
        )
        .unwrap();
        let exec_err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--atomic".into(),
            "--commands".into(),
            bad_cmd_path.display().to_string(),
        ])
        .unwrap_err();
        assert_eq!(exec_err.code, "exec");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_image_flip_and_crop_work_end_to_end() {
        let dir = temp_dir("image_ops");
        let doc_path = dir.join("imgs.duckx");

        let mut doc = Document::new();
        let rgba = [
            255, 0, 0, 255, // (0,0) red
            0, 255, 0, 255, // (1,0) green
            0, 0, 255, 255, // (0,1) blue
            255, 255, 0, 255, // (1,1) yellow
        ];
        let png = RasterFormat::Png.encode_rgba(2, 2, &rgba).unwrap();
        let id = doc
            .add_image("Pic", 20.0, 20.0, &png, Transform2D::IDENTITY, None)
            .unwrap();
        let key = doc.object(id).unwrap().key().to_string();
        std::fs::write(&doc_path, save_duckx(&doc).unwrap()).unwrap();

        let flip_out = run_args(&[
            "image".into(),
            "flip".into(),
            doc_path.display().to_string(),
            "--key".into(),
            key.clone(),
            "--axis".into(),
            "h".into(),
            "--json".into(),
        ])
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&flip_out).unwrap()["ok"],
            true
        );

        let crop_out = run_args(&[
            "image".into(),
            "crop".into(),
            doc_path.display().to_string(),
            "--key".into(),
            key,
            "--rect".into(),
            "0,0,1,1".into(),
            "--json".into(),
        ])
        .unwrap();
        let crop_val: serde_json::Value = serde_json::from_str(&crop_out).unwrap();
        let crop_key = crop_val["key"].as_str().unwrap().to_string();

        let loaded = load_duckx_package(&std::fs::read(&doc_path).unwrap()).unwrap();
        assert_eq!(loaded.document.object_count(), 2);
        let crop_id = loaded.document.object_by_key(&crop_key).unwrap();
        let Payload::Image(cropped_img) = loaded.document.object_payload(crop_id).unwrap() else {
            panic!("expected image");
        };
        let bytes = loaded.document.asset_bytes(cropped_img.asset).unwrap();
        let decoded = duckx_render::decode_image_bytes(&bytes).unwrap();
        // After horizontal flip, (0,0) is green.
        assert_eq!(&decoded.rgba[0..4], &[0, 255, 0, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_export_frame_scale_padding_and_bg() {
        let dir = temp_dir("export_frame");
        let doc_path = dir.join("board.duckx");
        let cmd_path = dir.join("cmds.json");
        let out_png = dir.join("frame.png");

        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_frame", "name": "Hero", "x": 0.0, "y": 0.0, "width": 160.0, "height": 100.0, "stroke_width": 0.0, "as": "f" },
                { "cmd": "add_rect", "name": "Pill", "x": 20.0, "y": 20.0, "width": 60.0, "height": 30.0, "parent_key": "$f" },
                { "cmd": "add_object", "name": "BM", "kind": "bookmark", "data": { "label": "Tag" }, "x": 300.0, "y": 0.0 }
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--commands".into(),
            cmd_path.display().to_string(),
        ])
        .unwrap();

        let exp_json = run_args(&[
            "export".into(),
            doc_path.display().to_string(),
            "--frame".into(),
            "Hero".into(),
            "--scale".into(),
            "1.0".into(),
            "--padding".into(),
            "10".into(),
            "--bg".into(),
            "#102030".into(),
            "--out".into(),
            out_png.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&exp_json).unwrap();
        assert_eq!(val["width"], 180);
        assert_eq!(val["height"], 120);
        let decoded = duckx_render::decode_image_bytes(&std::fs::read(&out_png).unwrap()).unwrap();
        assert_eq!(&decoded.rgba[0..4], &[0x10, 0x20, 0x30, 0xff]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_lint_exit_codes_and_fs_sandbox_work() {
        let dir = temp_dir("lint_sandbox");
        let inside = dir.join("work");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let doc_path = inside.join("layout.duckx");
        let bad_cmds = inside.join("bad_layout.json");
        let escape_cmds = inside.join("escape.json");
        let clean_cmds = inside.join("clean.json");
        let outside_img = outside.join("secret.png");
        std::fs::write(&outside_img, b"fake").unwrap();

        // Overflowing child inside a small Frame triggers strict lint failure (exit code 3)
        std::fs::write(
            &bad_cmds,
            r#"[
                { "cmd": "add_frame", "name": "Small", "x": 0.0, "y": 0.0, "width": 100.0, "height": 80.0, "as": "f" },
                { "cmd": "add_rect", "name": "Wide", "x": 10.0, "y": 10.0, "width": 150.0, "height": 40.0, "parent_key": "$f" }
            ]"#,
        )
        .unwrap();
        let strict_err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--strict".into(),
            "--commands".into(),
            bad_cmds.display().to_string(),
        ])
        .unwrap_err();
        assert_eq!(strict_err.code, "lint");
        assert_eq!(strict_err.exit_code(), 3);
        assert!(!doc_path.exists());

        // Without --strict, save succeeds and `lint --strict` detects it
        let crit_out = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--critique".into(),
            "--commands".into(),
            bad_cmds.display().to_string(),
        ])
        .unwrap();
        let crit_val: serde_json::Value = serde_json::from_str(&crit_out).unwrap();
        assert!(crit_val["lint"]["warning_count"].as_u64().unwrap() >= 1);

        let lint_err = run_args_structured(&[
            "lint".into(),
            doc_path.display().to_string(),
            "--strict".into(),
        ])
        .unwrap_err();
        assert_eq!(lint_err.exit_code(), 3);

        // --no-fs and --allow-dir return sandbox exit code 4
        std::fs::write(
            &escape_cmds,
            serde_json::json!([
                { "cmd": "add_image", "name": "X", "file_path": outside_img.display().to_string() }
            ])
            .to_string(),
        )
        .unwrap();
        let no_fs_err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--no-fs".into(),
            "--commands".into(),
            escape_cmds.display().to_string(),
        ])
        .unwrap_err();
        assert_eq!(no_fs_err.exit_code(), 4);

        let allow_err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--allow-dir".into(),
            inside.display().to_string(),
            "--commands".into(),
            escape_cmds.display().to_string(),
        ])
        .unwrap_err();
        assert_eq!(allow_err.exit_code(), 4);

        // StackLayout + fit_frame creates clean zero-finding layout
        let clean_doc = inside.join("clean.duckx");
        std::fs::write(
            &clean_cmds,
            r#"[
                { "cmd": "add_frame", "name": "Card", "x": 20.0, "y": 20.0, "width": 100.0, "height": 100.0, "as": "c" },
                { "cmd": "add_rect", "name": "R1", "width": 120.0, "height": 40.0, "stroke_width": 0.0, "parent_key": "$c", "as": "r1" },
                { "cmd": "add_rect", "name": "R2", "width": 120.0, "height": 40.0, "stroke_width": 0.0, "parent_key": "$c", "as": "r2" },
                { "cmd": "stack_layout", "keys": ["$r1", "$r2"], "direction": "column", "gap": 10.0, "padding": 16.0, "frame_key": "$c", "fit_frame": true }
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            clean_doc.display().to_string(),
            "--create".into(),
            "--strict".into(),
            "--allow-dir".into(),
            inside.display().to_string(),
            "--commands".into(),
            clean_cmds.display().to_string(),
        ])
        .unwrap();

        let lint_ok = run_args(&["lint".into(), clean_doc.display().to_string()]).unwrap();
        assert_eq!(lint_ok, "OK lint: 0 findings");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_share_encode_decode_import_and_batch_command_works_without_render() {
        let dir = temp_dir("share");
        let src_doc = dir.join("src.duckx");
        let dst_doc = dir.join("dst.duckx");
        let cmds_path = dir.join("cmds.json");

        std::fs::write(
            &cmds_path,
            r#"[
                { "cmd": "add_node", "name": "SrcVal", "kind": "value", "params": { "value": 7.5 }, "x": 100, "y": 50, "as": "v" },
                { "cmd": "add_node", "name": "SrcMath", "kind": "math", "params": { "op": "mul", "a": 1.0, "b": 3.0 }, "x": 400, "y": 50, "as": "m" },
                { "cmd": "connect_by_keys", "from_key": "$v", "from_socket": "value", "to_key": "$m", "to_socket": "a" }
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            src_doc.display().to_string(),
            "--create".into(),
            "--commands".into(),
            cmds_path.display().to_string(),
        ])
        .unwrap();

        let encoded_json = run_args(&[
            "share".into(),
            "encode".into(),
            src_doc.display().to_string(),
            "--all".into(),
            "--json".into(),
        ])
        .unwrap();
        let encoded: serde_json::Value = serde_json::from_str(&encoded_json).unwrap();
        let code = encoded["code"].as_str().unwrap().to_string();
        assert_eq!(encoded["node_count"].as_u64(), Some(2));
        assert_eq!(encoded["connection_count"].as_u64(), Some(1));

        let decoded_json = run_args(&[
            "share".into(),
            "decode".into(),
            format!("https://duckx.app/canvas#share={code}"),
            "--json".into(),
        ])
        .unwrap();
        let decoded: serde_json::Value = serde_json::from_str(&decoded_json).unwrap();
        assert_eq!(decoded["node_count"].as_u64(), Some(2));
        assert_eq!(decoded["connection_count"].as_u64(), Some(1));

        let imported_json = run_args(&[
            "share".into(),
            "import".into(),
            dst_doc.display().to_string(),
            code.clone(),
            "--create".into(),
            "--x".into(),
            "250".into(),
            "--y".into(),
            "150".into(),
            "--json".into(),
        ])
        .unwrap();
        let imported: serde_json::Value = serde_json::from_str(&imported_json).unwrap();
        assert_eq!(imported["node_count"].as_u64(), Some(2));
        assert_eq!(imported["connection_count"].as_u64(), Some(1));

        // Batch `import_share_code` with `"as"` alias
        let batch_doc = dir.join("batch.duckx");
        let batch_cmds = dir.join("batch_cmds.json");
        std::fs::write(
            &batch_cmds,
            serde_json::json!([
                { "cmd": "import_share_code", "code": code, "x": 0.0, "y": 0.0, "as": "grp" },
                { "cmd": "rename_by_key", "key": "$grp[0]", "name": "RenamedVal" }
            ])
            .to_string(),
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            batch_doc.display().to_string(),
            "--create".into(),
            "--commands".into(),
            batch_cmds.display().to_string(),
        ])
        .unwrap();
        let loaded = load_package_from_path(&batch_doc).unwrap();
        assert_eq!(loaded.document.object_count(), 2);
        assert_eq!(loaded.document.connection_count(), 1);
        assert!(
            loaded
                .document
                .objects_by_name("RenamedVal")
                .len()
                == 1
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_composites_and_reorders_blending_layers() {
        let dir = temp_dir("render_node_blend_layers");
        let doc_path = dir.join("layers.duckx");
        let cmd_path = dir.join("graph.json");
        let reorder_path = dir.join("reorder.json");
        let out_before = dir.join("before.png");
        let out_after = dir.join("after.png");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "Base", "kind": "color", "params": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "as": "base" },
                { "cmd": "add_node", "name": "Red", "kind": "color", "params": { "r": 0.78431374, "g": 0.0, "b": 0.0, "a": 1.0 }, "as": "red" },
                { "cmd": "add_node", "name": "Blue", "kind": "color", "params": { "r": 0.0, "g": 0.0, "b": 0.8627451, "a": 1.0 }, "as": "blue" },
                {
                    "cmd": "add_node",
                    "name": "Layers",
                    "kind": "blending_effect",
                    "params": {
                        "layers": [
                            { "name": "Base", "mode": "normal", "opacity": 100.0 },
                            { "name": "Red Bottom", "mode": "normal", "opacity": 100.0 },
                            { "name": "Blue Top", "mode": "normal", "opacity": 100.0 }
                        ]
                    },
                    "as": "layers"
                },
                { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
                { "cmd": "connect_by_keys", "from_key": "$base", "from_socket": "image", "to_key": "$layers", "to_socket": "image_a" },
                { "cmd": "connect_by_keys", "from_key": "$red", "from_socket": "image", "to_key": "$layers", "to_socket": "image_b" },
                { "cmd": "connect_by_keys", "from_key": "$blue", "from_socket": "image", "to_key": "$layers", "to_socket": "layer_2" },
                { "cmd": "connect_by_keys", "from_key": "$layers", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
            ]"#,
        )
        .unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();

        run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_before.display().to_string(),
        ])
        .unwrap();
        let px_before = duckx_render::decode_image_bytes(&std::fs::read(&out_before).unwrap()).unwrap();
        assert_eq!(&px_before.rgba[..4], &[0, 0, 220, 255]);

        let loaded_doc = load_package_from_path(&doc_path).unwrap().document;
        let layers_id = loaded_doc.objects_by_name("Layers")[0];
        let key_str = loaded_doc.object(layers_id).unwrap().key().to_string();
        std::fs::write(
            &reorder_path,
            serde_json::json!([
                { "cmd": "reorder_blend_layer", "key": key_str, "from_index": 1, "to_index": 2 }
            ])
            .to_string(),
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            reorder_path.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();

        run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_after.display().to_string(),
        ])
        .unwrap();
        let px_after = duckx_render::decode_image_bytes(&std::fs::read(&out_after).unwrap()).unwrap();
        assert_eq!(&px_after.rgba[..4], &[200, 0, 0, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_extended_blend_modes() {
        let dir = temp_dir("render_node_extended_blend_modes");
        let doc_path = dir.join("extended_blend.duckx");
        let cmd_path = dir.join("graph.json");

        let cases = [
            ("difference", [180u8, 120, 60], [100u8, 200, 20], [80u8, 80, 40]),
            ("linear_dodge", [180u8, 120, 60], [100u8, 200, 20], [255u8, 255, 80]),
            ("soft_light", [128u8, 128, 128], [128u8, 128, 128], [128u8, 128, 128]),
            ("hue", [128u8, 128, 128], [255u8, 0, 0], [128u8, 128, 128]),
        ];

        for (idx, (mode, base_rgb, top_rgb, expected_rgb)) in cases.iter().enumerate() {
            let out_png = dir.join(format!("{mode}.png"));
            std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
            let cmds = serde_json::json!([
                {
                    "cmd": "add_node",
                    "name": "Base",
                    "kind": "color",
                    "params": {
                        "r": f32::from(base_rgb[0]) / 255.0,
                        "g": f32::from(base_rgb[1]) / 255.0,
                        "b": f32::from(base_rgb[2]) / 255.0,
                        "a": 1.0
                    },
                    "as": "base"
                },
                {
                    "cmd": "add_node",
                    "name": "Top",
                    "kind": "color",
                    "params": {
                        "r": f32::from(top_rgb[0]) / 255.0,
                        "g": f32::from(top_rgb[1]) / 255.0,
                        "b": f32::from(top_rgb[2]) / 255.0,
                        "a": 1.0
                    },
                    "as": "top"
                },
                {
                    "cmd": "add_node",
                    "name": "Layers",
                    "kind": "blending_effect",
                    "params": {
                        "layers": [
                            { "name": "Base", "mode": "normal", "opacity": 100.0 },
                            { "name": "Top", "mode": mode, "opacity": 100.0 }
                        ]
                    },
                    "as": "layers"
                },
                { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
                { "cmd": "connect_by_keys", "from_key": "$base", "from_socket": "image", "to_key": "$layers", "to_socket": "image_a" },
                { "cmd": "connect_by_keys", "from_key": "$top", "from_socket": "image", "to_key": "$layers", "to_socket": "image_b" },
                { "cmd": "connect_by_keys", "from_key": "$layers", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
            ]);
            std::fs::write(&cmd_path, cmds.to_string()).unwrap();

            run_args(&[
                "exec".into(),
                doc_path.display().to_string(),
                "--commands".into(),
                cmd_path.display().to_string(),
                "--out".into(),
                doc_path.display().to_string(),
            ])
            .unwrap();
            run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "Out".into(),
                "--out".into(),
                out_png.display().to_string(),
            ])
            .unwrap();

            let decoded = duckx_render::decode_image_bytes(&std::fs::read(&out_png).unwrap()).unwrap();
            assert_eq!(
                &decoded.rgba[..3],
                expected_rgb,
                "case {idx} ({mode}) mismatch"
            );
            assert_eq!(decoded.rgba[3], 255);
        }

        // Verify dissolve renders deterministically with binary base/top pixels at 50% opacity.
        let dissolve_png = dir.join("dissolve.png");
        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        let cmds = serde_json::json!([
            { "cmd": "add_node", "name": "Base", "kind": "color", "params": { "r": 0.039215688, "g": 0.078431375, "b": 0.11764706, "a": 1.0 }, "as": "base" },
            { "cmd": "add_node", "name": "Top", "kind": "color", "params": { "r": 0.8235294, "g": 0.8627451, "b": 0.9019608, "a": 1.0 }, "as": "top" },
            {
                "cmd": "add_node",
                "name": "Layers",
                "kind": "blending_effect",
                "params": {
                    "layers": [
                        { "name": "Base", "mode": "normal", "opacity": 100.0 },
                        { "name": "Top", "mode": "dissolve", "opacity": 50.0 }
                    ]
                },
                "as": "layers"
            },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
            { "cmd": "connect_by_keys", "from_key": "$base", "from_socket": "image", "to_key": "$layers", "to_socket": "image_a" },
            { "cmd": "connect_by_keys", "from_key": "$top", "from_socket": "image", "to_key": "$layers", "to_socket": "image_b" },
            { "cmd": "connect_by_keys", "from_key": "$layers", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
        ]);
        std::fs::write(&cmd_path, cmds.to_string()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();
        run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            dissolve_png.display().to_string(),
        ])
        .unwrap();
        let decoded = duckx_render::decode_image_bytes(&std::fs::read(&dissolve_png).unwrap()).unwrap();
        let mut saw_base = false;
        let mut saw_top = false;
        for &px in decoded.rgba.as_chunks::<4>().0 {
            if px == [10, 20, 30, 255] {
                saw_base = true;
            } else if px == [210, 220, 230, 255] {
                saw_top = true;
            } else {
                panic!("unexpected dissolve pixel {px:?}");
            }
        }
        assert!(saw_base && saw_top);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_path_stroke_align_create_patch_inspect_and_outline_works() {
        let dir = temp_dir("stroke_align");
        let doc_path = dir.join("stroke_align.duckx");
        let cmds_path = dir.join("cmds.json");

        std::fs::write(
            &cmds_path,
            r#"[
                {
                    "cmd": "add_rect",
                    "name": "InnerBox",
                    "x": 0.0,
                    "y": 0.0,
                    "width": 100.0,
                    "height": 40.0,
                    "stroke": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 },
                    "stroke_width": 8.0,
                    "stroke_align": "inner",
                    "as": "inner"
                },
                {
                    "cmd": "add_rect",
                    "name": "OuterBox",
                    "x": 200.0,
                    "y": 0.0,
                    "width": 100.0,
                    "height": 40.0,
                    "stroke": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 },
                    "stroke_width": 8.0,
                    "stroke_align": "inner",
                    "as": "outer"
                },
                {
                    "cmd": "patch_object",
                    "key": "$outer",
                    "patch": { "stroke_align": "outer" }
                }
            ]"#,
        )
        .unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--commands".into(),
            cmds_path.display().to_string(),
        ])
        .unwrap();

        let got_json = run_args(&[
            "get".into(),
            doc_path.display().to_string(),
            "--names".into(),
            "InnerBox,OuterBox".into(),
            "--json".into(),
        ])
        .unwrap();
        let objects: Vec<serde_json::Value> = serde_json::from_str(&got_json).unwrap();
        let inner_obj = objects
            .iter()
            .find(|o| o["name"] == "InnerBox")
            .expect("InnerBox");
        let outer_obj = objects
            .iter()
            .find(|o| o["name"] == "OuterBox")
            .expect("OuterBox");
        assert_eq!(inner_obj["data"]["stroke_align"], "inner");
        assert_eq!(outer_obj["data"]["stroke_align"], "outer");

        let outer_key = outer_obj["key"].as_str().unwrap().to_string();
        let outline_cmds = dir.join("outline.json");
        std::fs::write(
            &outline_cmds,
            serde_json::json!([
                { "cmd": "outline_stroke", "keys": [outer_key] }
            ])
            .to_string(),
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            outline_cmds.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();

        let loaded = load_package_from_path(&doc_path).unwrap().document;
        let outer_id = loaded.objects_by_name("OuterBox")[0];
        let duckx_core::Payload::Path(outlined) = loaded.object_payload(outer_id).unwrap() else {
            panic!("expected outlined path");
        };
        assert!((outlined.size().x - 116.0).abs() < 0.25);
        assert!((outlined.size().y - 56.0).abs() < 0.25);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn color_and_color_ramp_schema_and_exec() {
        let dir = temp_dir("color-ramp-cli");
        let doc_path = dir.join("ramp.duckx");
        run_args(&["init".into(), doc_path.display().to_string(), "--json".into()]).unwrap();

        let color_schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:color".into(),
            "--json".into(),
        ]);
        assert!(color_schema.is_ok(), "color schema failed: {color_schema:?}");
        let ramp_schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:color_ramp".into(),
            "--json".into(),
        ]);
        assert!(ramp_schema.is_ok(), "color_ramp schema failed: {ramp_schema:?}");

        let cmds = serde_json::json!([
            { "cmd": "add_node", "name": "C", "kind": "color", "params": { "r": 0.2, "g": 0.4, "b": 0.8, "a": 1.0 }, "as": "c" },
            { "cmd": "add_node", "name": "R", "kind": "color_ramp", "params": { "color_mode": "hsv", "hue_interpolation": "near", "factor": 0.5, "stops": [ { "position": 0.0, "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, { "position": 1.0, "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } ] }, "as": "r" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$c", "from_socket": "image", "to_key": "$r", "to_socket": "factor" },
            { "cmd": "connect_by_keys", "from_key": "$r", "from_socket": "image", "to_key": "$out", "to_socket": "image" }
        ]);
        let cmds_path = dir.join("cmds.json");
        std::fs::write(&cmds_path, serde_json::to_vec(&cmds).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--out".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

        #[cfg(feature = "render")]
        {
            let out_png = dir.join("out.png");
            run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "Out".into(),
                "--out".into(),
                out_png.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            assert!(out_png.exists());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_boolean_logic_compare_and_if_else_parity() {
        let dir = temp_dir("bool_nodes");
        let doc_path = dir.join("bool.duckx");
        run_args(&["init".into(), doc_path.display().to_string(), "--json".into()]).unwrap();

        let schema_json = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:if_else".into(),
            "--json".into(),
        ])
        .unwrap();
        let parsed_schema: serde_json::Value = serde_json::from_str(&schema_json).unwrap();
        assert_eq!(parsed_schema["category"], "math");
        assert_eq!(parsed_schema["subcategory"], "boolean_logic");

        for kind in ["node:boolean", "node:logic", "node:compare", "node:if_else"] {
            let res = run_args(&["schema".into(), "--kind".into(), kind.into(), "--json".into()]);
            assert!(res.is_ok(), "schema failed for {kind}: {res:?}");
        }

        let cmds = serde_json::json!([
            { "cmd": "add_node", "name": "Flag", "kind": "boolean", "params": { "value": true }, "as": "flag" },
            { "cmd": "add_node", "name": "Gate", "kind": "boolean_math", "params": { "op": "not", "a": false, "b": false }, "as": "gate" },
            { "cmd": "add_node", "name": "Cmp", "kind": "compare", "params": { "data_type": "number", "op": "greater_than", "a_num": 5.0, "b_num": 2.0 }, "as": "cmp" },
            { "cmd": "add_node", "name": "Red", "kind": "color", "params": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "as": "red" },
            { "cmd": "add_node", "name": "Blue", "kind": "color", "params": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 }, "as": "blue" },
            { "cmd": "add_node", "name": "Switch", "kind": "if_else", "params": { "data_type": "image", "condition": false }, "as": "sw" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$flag", "from_socket": "value", "to_key": "$gate", "to_socket": "a" },
            { "cmd": "connect_by_keys", "from_key": "$cmp", "from_socket": "result", "to_key": "$sw", "to_socket": "condition" },
            { "cmd": "connect_by_keys", "from_key": "$red", "from_socket": "image", "to_key": "$sw", "to_socket": "true" },
            { "cmd": "connect_by_keys", "from_key": "$blue", "from_socket": "image", "to_key": "$sw", "to_socket": "false" },
            { "cmd": "connect_by_keys", "from_key": "$sw", "from_socket": "result", "to_key": "$out", "to_socket": "image" }
        ]);
        let cmds_path = dir.join("cmds.json");
        std::fs::write(&cmds_path, serde_json::to_vec(&cmds).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--out".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

        #[cfg(feature = "render")]
        {
            let out_png = dir.join("out.png");
            run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "Out".into(),
                "--out".into(),
                out_png.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            assert!(out_png.exists());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_reroute_node_parity() {
        let dir = temp_dir("reroute_node");
        let doc_path = dir.join("reroute.duckx");
        run_args(&["init".into(), doc_path.display().to_string(), "--json".into()]).unwrap();

        let schema_json = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:reroute".into(),
            "--json".into(),
        ])
        .unwrap();
        let parsed_schema: serde_json::Value = serde_json::from_str(&schema_json).unwrap();
        assert_eq!(parsed_schema["category"], "utilities");

        let sockets_json = run_args(&[
            "sockets".into(),
            "--kind".into(),
            "node:reroute".into(),
            "--json".into(),
        ])
        .unwrap();
        assert!(sockets_json.contains("input") && sockets_json.contains("output"));

        let cmds = serde_json::json!([
            { "cmd": "add_node", "name": "Red", "kind": "color", "params": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "as": "red" },
            { "cmd": "add_node", "name": "Blue", "kind": "color", "params": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 }, "as": "blue" },
            { "cmd": "add_node", "name": "Hub", "kind": "reroute", "as": "hub" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$red", "from_socket": "image", "to_key": "$hub", "to_socket": "input" },
            { "cmd": "connect_by_keys", "from_key": "$hub", "from_socket": "output", "to_key": "$out", "to_socket": "image" },
            { "cmd": "disconnect_by_keys", "to_key": "$hub", "to_socket": "input" },
            { "cmd": "connect_by_keys", "from_key": "$blue", "from_socket": "image", "to_key": "$hub", "to_socket": "input" },
            { "cmd": "place_node_on_wire", "name": "Hub2", "kind": "reroute", "to_key": "$out", "to_socket": "image", "as": "hub2" },
            { "cmd": "dissolve_reroute", "key": "$hub2" },
            { "cmd": "add_node", "name": "InvA", "kind": "invert", "as": "inv_a" },
            { "cmd": "add_node", "name": "InvB", "kind": "invert", "as": "inv_b" },
            { "cmd": "connect_by_keys", "from_key": "$blue", "from_socket": "image", "to_key": "$inv_a", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$blue", "from_socket": "image", "to_key": "$inv_b", "to_socket": "image" },
            { "cmd": "bundle_wires_with_reroute", "from_key": "$blue", "from_socket": "image", "name": "BlueBus", "x": 120, "y": 40, "as": "bus" }
        ]);
        let cmds_path = dir.join("cmds.json");
        std::fs::write(&cmds_path, serde_json::to_vec(&cmds).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--out".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

        #[cfg(feature = "render")]
        {
            let out_png = dir.join("out.png");
            run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "Out".into(),
                "--out".into(),
                out_png.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let decoded =
                duckx_render::decode_image_bytes(&std::fs::read(&out_png).unwrap()).unwrap();
            assert_eq!(&decoded.rgba[0..4], &[0, 0, 255, 255]);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_reports_expanded_image_and_code_formats() {
        let out = run_args(&["schema".into(), "--json".into()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let exts = v["supported_image_extensions"].as_array().unwrap();
        assert!(exts.iter().any(|e| e == "tga"));
        assert!(exts.iter().any(|e| e == "psd"));
        assert!(exts.iter().any(|e| e == "dpx"));
        assert!(exts.iter().any(|e| e == "pfm"));
        let fmts = v["output_image_formats"].as_array().unwrap();
        for f in ["png", "jpeg", "tiff", "exr", "webp", "bmp", "tga", "qoi", "hdr", "pnm"] {
            assert!(fmts.iter().any(|e| e == f), "missing output format {f}");
        }
        let langs = v["code_languages"].as_array().unwrap();
        assert!(langs.len() >= 30);
        assert!(langs.iter().any(|l| l["id"] == "zig"));
        assert!(langs.iter().any(|l| l["id"] == "powershell"));
        assert!(langs.iter().any(|l| l["id"] == "dockerfile"));
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_export_and_render_node_support_extended_formats() {
        let dir = temp_dir("extended_formats");
        let doc_path = dir.join("doc.duckx");
        run_args(&["init".into(), doc_path.display().to_string(), "--force".into()]).unwrap();

        let cmds = serde_json::json!([
            { "cmd": "add_rect", "name": "Card", "width": 64, "height": 64, "fill": { "r": 0.2, "g": 0.6, "b": 0.9, "a": 1.0 } },
            { "cmd": "add_node", "name": "Color", "kind": "color", "params": { "r": 0.9, "g": 0.3, "b": 0.2, "a": 1.0 }, "as": "src" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$out", "to_socket": "image" }
        ]);
        let cmds_path = dir.join("cmds.json");
        std::fs::write(&cmds_path, serde_json::to_vec(&cmds).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();

        for ext in ["tga", "qoi", "tif"] {
            let out_file = dir.join(format!("export.{ext}"));
            run_args(&[
                "export".into(),
                doc_path.display().to_string(),
                "--out".into(),
                out_file.display().to_string(),
            ])
            .unwrap();
            let dec = duckx_render::decode_image_bytes(&std::fs::read(&out_file).unwrap()).unwrap();
            assert!(dec.width > 0 && dec.height > 0);
        }

        for ext in ["tga", "qoi", "hdr", "pnm"] {
            let out_file = dir.join(format!("node.{ext}"));
            run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "Out".into(),
                "--out".into(),
                out_file.display().to_string(),
            ])
            .unwrap();
            let dec = duckx_render::decode_image_bytes(&std::fs::read(&out_file).unwrap()).unwrap();
            assert!(dec.width > 0 && dec.height > 0);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_animated_image_schema_sockets_and_add_command() {
        let dir = temp_dir("anim_cli");
        let doc_path = dir.join("anim.duckx");
        let gif_path = dir.join("sample.gif");
        let cmds_path = dir.join("cmds.json");

        // Minimal valid 2-frame 2x2 GIF89a (frame 0 red, frame 1 blue).
        let gif_bytes = b"GIF89a\x02\x00\x02\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff\
!\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00\
!\xf9\x04\x04\x06\x00\x00\x00,\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x02\x84\x51\x00\
!\xf9\x04\x04\x08\x00\x00\x00,\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x02\x8c\x53\x00;";
        std::fs::write(&gif_path, gif_bytes).unwrap();

        run_args(&["init".into(), doc_path.display().to_string(), "--force".into()]).unwrap();

        let kind_schema =
            run_args(&["schema".into(), "--kind".into(), "animated_image".into()]).unwrap();
        let ks_val: serde_json::Value = serde_json::from_str(&kind_schema).unwrap();
        assert_eq!(ks_val["kind"], "animated_image");

        let socks = run_args(&[
            "sockets".into(),
            "--kind".into(),
            "animated_image".into(),
            "--json".into(),
        ])
        .unwrap();
        assert!(serde_json::from_str::<Vec<serde_json::Value>>(&socks).unwrap().is_empty());

        let cmds = serde_json::json!([
            {
                "cmd": "add_animated_image",
                "name": "Loop",
                "file_path": gif_path.display().to_string(),
                "width": 64.0,
                "height": 64.0,
                "as": "anim"
            }
        ]);
        std::fs::write(&cmds_path, serde_json::to_vec(&cmds).unwrap()).unwrap();

        let exec_out = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--allow-dir".into(),
            dir.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let exec_val: serde_json::Value = serde_json::from_str(&exec_out).unwrap();
        let anim_key = exec_val[0]["key"]
            .as_str()
            .expect("created key")
            .to_string();
        assert!(!anim_key.is_empty());

        #[cfg(feature = "render")]
        {
            let extract_out = run_args(&[
                "image".into(),
                "extract-frame".into(),
                doc_path.display().to_string(),
                "--key".into(),
                anim_key,
                "--frame".into(),
                "1".into(),
                "--json".into(),
            ])
            .unwrap();
            let ev: serde_json::Value = serde_json::from_str(&extract_out).unwrap();
            assert_eq!(ev["ok"], true);
            assert_eq!(ev["frame"], 1);
            assert_eq!(ev["pixel_width"], 2);
            assert_eq!(ev["pixel_height"], 2);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

}
