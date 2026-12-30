//! Headless CLI library for Duckx Canvas.
//!
//! Operates on `.duckx` v4 packages (v2/v3 files still open) via [`duckx_core`], [`duckx_render`],
//! and [`duckx_services`] without any GUI/GPUI runtime dependency.

#[cfg(feature = "ai")]
mod ai_cmd;
#[cfg(feature = "render")]
mod image_cmd;
pub mod live_client;
pub mod mcp;
#[cfg(feature = "plugins")]
mod plugins_cmd;
mod presets_cmd;
mod schema_cmd;

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use duckx_core::{
    Aabb, Command, Document, FlowEndInspect, FlowInspect, FsPolicy, ImportSharedNodes,
    InspectOptions, LintOptions, LoadedPackage, ObjectId, ObjectInspect, Payload, Rgba,
    SaveOptions, Session, ShareEncodeOptions, Vec2, canonical_kind_name, collect_subtree_ids,
    decode_node_share_code, encode_nodes_share_code, flows_text, inspect_document_with_options,
    inspect_flows, inspect_object_with_options, inspect_subtree_with_options, lint_document,
    load_duckx_package, resolve_object_reference, save_duckx_to_path, split_duckx_reference,
};
#[cfg(feature = "render")]
use duckx_core::{NodeKind, NodeParams, OutputImageFormat, is_frame};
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

    pub fn recovery(message: impl Into<String>) -> Self {
        Self {
            code: "recovery",
            message: message.into(),
        }
    }

    /// Semantic process exit code:
    /// - `0`: success
    /// - `1`: runtime/io/exec/render/ocr/not_found/exists error
    /// - `2`: CLI usage or parse error
    /// - `3`: strict lint check failed
    /// - `4`: filesystem sandbox violation (`--no-fs` / `--allow-dir`)
    /// - `5`: package recovery safety refusal (use `--allow-recovery` only after inspection)
    pub fn exit_code(&self) -> i32 {
        match self.code {
            "usage" | "parse" => 2,
            "lint" => 3,
            "sandbox" => 4,
            "recovery" => 5,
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
    "duckx-cli — headless Duckx Canvas tool (.duckx v4)

USAGE:
  duckx-cli init <file.duckx> [--force] [--json]
  duckx-cli inspect [<file.duckx>[/<object>]] [--json] [--text] [--full] [--sockets] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli spatial [<file.duckx>[/<object>]] [--json] [--text] [--in-viewport] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli map [<file.duckx>[/<object>]] [--width <cols>] [--height <rows>] [--in-rect x,y,w,h] [--in-viewport] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli flows [<file.duckx>[/<object>]] [--ref <selector>] [--text] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli lint [<file.duckx>] [--strict] [--no-overlap] [--no-overflow] [--no-text-overflow] [--no-contrast] [--no-flow-crossing] [--json] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli get [<file.duckx>[/<object>]] [--ref <selector> | --keys k1,k2 | --names n1,n2 | <key|name|path>...] [--tree] [--sockets] [--text] [--json] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli query [<file.duckx>] [--kind <k>] [--name <substr>] [--parent <key|root>] [--in-rect x,y,w,h] [--in-viewport] [--full] [--sockets] [--text] [--json] [--live] [--live-target|--target|-t <id|file>]
  duckx-cli sockets [<file.duckx> (--key <key> | --name <name>) | --kind <kind> | --live (--ref <selector> | --key <key> | --name <name>)] [--live-target|--target|-t <id|file>] [--json]
  duckx-cli schema [--kind <kind> | --cmd <name>] [--json]
  duckx-cli exec [<file.duckx>] (--commands <commands.json|inline|-> | --commands-json <json>) [--out <out.duckx>] [--create] [--dry-run] [--atomic] [--sync-metrics] [--critique] [--strict] [--text] [--render <path.png>] [--render-bg <hex|transparent>] [--render-padding <f32>] [--render-scale <f32>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--agent <name>] [--color <hex|name>] [--label <text>] [--instant] [--no-fs | --allow-dir <dir>] [--json]
  duckx-cli live <list|ping|context|viewport|flush|undo|redo|checkpoint|rollback|list-checkpoints|save> [...] [--target|--live-target|-t <id|file>] [--text] [--json]
  duckx-cli image <flip|crop|extract-frame> <file.duckx> --key <key> ... [--out <out.duckx>] [--json]
  duckx-cli export [<file.duckx>[/<object>]] --out <path.png|jpg|webp|bmp|tga|qoi|tif|svg> [--out <path2>...] [--ref <selector>] [--keys k1,k2] [--container|--frame <key-or-name>] [--scale <f32>] [--padding <f32>] [--bg <hex|transparent>] [--live] [--live-target|--target|-t <id|file>] [--allow-dir <dir>] [--json]
  duckx-cli import <file.duckx> --from <input-file> [--out <out.duckx>] [--params <json>] [--plugins-dir <dir>] [--no-fs | --allow-dir <dir>] [--json]
  duckx-cli render-node [<file.duckx>] [--sink <key-or-name>] --out <path.png|jpg|tif|exr|webp|bmp|tga|qoi|hdr|pnm> [--format <png|jpeg|tiff|exr|webp|bmp|tga|qoi|hdr|pnm>] [--max-edge <px>] [--plugins-dir <dir>] [--models-dir <dir>] [--live] [--live-target|--target|-t <id|file>] [--json]
    A Noise node is add_node kind \"noise\". render-node evaluates it through an ImageOutput sink.
  duckx-cli share encode <file.duckx> [--keys k1,k2 | --all] [--keep-local-paths] [--json]
  duckx-cli share decode <code> [--json]
  duckx-cli share import <file.duckx> <code> [--x <f32>] [--y <f32>] [--out <out.duckx>] [--create] [--json]
  duckx-cli clipboard <copy|cut|paste|inspect> [<file.duckx>] [OPTIONS]
  duckx-cli rasterize [<file.duckx>[/<object>]] [--ref <sel> | --keys k1,k2] [--format png|jpeg|webp] [--scale <f32>] [--padding <f32>] [--replace] [--name <str>] [--out <out.duckx>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--json]
  duckx-cli ocr <image-path> [--engine <auto|openthaiv2|ppocrv6|ocrs|ai>] [--provider <id>] [--model <id>] [--mode <plain|markdown>] [--prompt <text>] [--json]
  duckx-cli models [--category <ocr|checkpoints|diffusion_models|vae|loras|upscale|vlm|embeddings|custom>] [--root <dir>] [--json]
  duckx-cli plugins <list|install|enable|disable|remove|check|run|run-script|check-builtin|update-builtin|runtime|setup-venv|install-deps> [...] [--json]
  duckx-cli presets <list|save|apply|remove> [...] [--json]
  duckx-cli mcp [--file <file.duckx>] [--attach [<auto|id|file>]] [--profile <full|compact>] [--no-images] [--log <path.jsonl>] [--no-fs | --allow-dir <dir>]
  duckx-cli --version
  duckx-cli --help
"
}

/// Runs CLI arguments (excluding argv[0]) and returns stdout text on success.
pub fn run_args(args: &[String]) -> Result<String, String> {
    run_args_structured(args).map_err(|e| e.message)
}

/// Returns concise usage text for a single top-level subcommand.
pub fn subcommand_usage(sub: &str) -> Option<&'static str> {
    let text = match sub {
        "init" => "USAGE:\n  duckx-cli init <file.duckx> [--force] [--json]\n",
        "inspect" => {
            "USAGE:\n  duckx-cli inspect [<file.duckx>[/<object>]] [--json] [--text] [--full] [--sockets] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "spatial" => {
            "USAGE:\n  duckx-cli spatial [<file.duckx>[/<object>]] [--json] [--text] [--in-viewport] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "map" => {
            "USAGE:\n  duckx-cli map [<file.duckx>[/<object>]] [--width <cols>] [--height <rows>] [--in-rect x,y,w,h] [--in-viewport] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "flows" => {
            "USAGE:\n  duckx-cli flows [<file.duckx>[/<object>]] [--ref <selector>] [--text] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "lint" => {
            "USAGE:\n  duckx-cli lint [<file.duckx>] [--strict] [--no-overlap] [--no-overflow] [--no-text-overflow] [--no-contrast] [--no-flow-crossing] [--json] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "get" => {
            "USAGE:\n  duckx-cli get [<file.duckx>[/<object>]] [--ref <selector> | --keys k1,k2 | --names n1,n2 | <key|name|path>...] [--tree] [--sockets] [--text] [--json] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "query" => {
            "USAGE:\n  duckx-cli query [<file.duckx>] [--kind <k>] [--name <substr>] [--parent <key|root>] [--in-rect x,y,w,h] [--in-viewport] [--full] [--sockets] [--text] [--json] [--live] [--live-target|--target|-t <id|file>]\n"
        }
        "sockets" => {
            "USAGE:\n  duckx-cli sockets [<file.duckx> (--key <key> | --name <name>) | --kind <kind> | --live (--ref <selector> | --key <key> | --name <name>)] [--live-target|--target|-t <id|file>] [--json]\n"
        }
        "schema" => {
            "USAGE:\n  duckx-cli schema [--kind <kind> | --cmd <command>] [--json]\n\nOPTIONS:\n  --kind <kind>   Show default payload, sockets, and paint/enum formats for an object or node kind.\n  --cmd <name>    Show summary and required/optional fields for a single batch command (e.g. add_path).\n  --json          Output JSON (default).\n"
        }
        "exec" => {
            "USAGE:\n  duckx-cli exec [<file.duckx>] (--commands <path|inline|-> | --commands-json <json>) [OPTIONS]\n\nOPTIONS:\n  --commands, -c <path|inline|->  Path to commands JSON, `-` for stdin, or inline JSON array/object.\n  --commands-json <json>          Inline JSON command object or array.\n  --out, -o <out.duckx>           Save output to a different path.\n  --create                        Create <file.duckx> if missing.\n  --dry-run                       Validate and observe without writing.\n  --atomic                        Wrap the batch in one undoable transaction.\n  --sync-metrics                  Sync ASCII/text metrics before lint/render.\n  --critique                      Include lint findings in JSON output.\n  --strict                        Roll back/fail (exit 3) on lint errors or warnings.\n  --text                          Emit compact plain-text observation.\n  --render <path.png>             Export a preview image after executing.\n  --render-bg <hex|transparent>   Background color for --render.\n  --render-padding <f32>          Padding around rendered bounds (default 0).\n  --render-scale <f32>            Scale factor for --render.\n  --allow-recovery                Explicitly overwrite files opened with recovery/newer app_version.\n  --live                          Execute against a running Duckx Canvas desktop window.\n  --live-target, --target, -t <id|file>  Target a specific live desktop instance (implies --live).\n  --agent <name>                  Agent name shown on the live cursor badge.\n  --color <hex|name>              Cursor badge fill color.\n  --label <text>                  Short action label for the live cursor badge.\n  --instant                       Skip live playback animation.\n  --no-fs | --allow-dir <dir>     Filesystem sandbox policy.\n  --json                          Output JSON.\n"
        }
        "live" => {
            "USAGE:\n  duckx-cli live <subcommand> [OPTIONS]\n\nSUBCOMMANDS:\n  list                          List running Duckx Canvas desktop instances.\n  ping                          Verify connectivity and epoch.\n  context                       Show viewport, selection, tool, mode, and object_count.\n  viewport                      Show exact viewport bounds, center, zoom, and visible objects.\n  flush                         Finish queued AI playback animations immediately.\n  undo                          Undo the last edit on the live window.\n  redo                          Redo the last undone edit.\n  checkpoint <tag>              Save a named snapshot before risky edits.\n  rollback <tag>                Restore a named snapshot.\n  list-checkpoints              List available snapshot tags.\n  save [--out <path>]           Save the live document to disk.\n\nOPTIONS:\n  --target, --live-target, -t <id|file>  Target instance ID, PID, address, or filename.\n  --out, -o <path>              Destination path for `live save`.\n  --text                        Plain-text output (for `context` and `viewport`).\n  --json                        Pretty JSON output.\n"
        }
        "image" => {
            "USAGE:\n  duckx-cli image <flip|crop|extract-frame> <file.duckx> --key <key> ... [--out <out.duckx>] [--json]\n"
        }
        "import" => {
            "USAGE:\n  duckx-cli import <file.duckx> --from <input-file> [--out <out.duckx>] [--params <json>] [--plugins-dir <dir>] [--no-fs | --allow-dir <dir>] [--json]\n"
        }
        "export" => {
            "USAGE:\n  duckx-cli export [<file.duckx>[/<object>]] --out <path> [--out <path2>...] [--ref <selector>] [--keys k1,k2] [--container|--frame <key-or-name>] [--scale <f32>] [--padding <f32>] [--bg <hex|transparent>] [--live] [--live-target|--target|-t <id|file>] [--allow-dir <dir>] [--json]\n"
        }
        "render-node" => {
            "USAGE:\n  duckx-cli render-node [<file.duckx>] [--sink <key-or-name>] --out <path> [--format <png|jpeg|tiff|exr|webp|bmp|tga|qoi|hdr|pnm>] [--max-edge <px>] [--plugins-dir <dir>] [--models-dir <dir>] [--live] [--live-target|--target|-t <id|file>] [--json]\n"
        }
        "share" => {
            "USAGE:\n  duckx-cli share encode <file.duckx> [--keys k1,k2 | --all] [--keep-local-paths] [--json]\n  duckx-cli share decode <code> [--json]\n  duckx-cli share import <file.duckx> <code> [--x <f32>] [--y <f32>] [--out <out.duckx>] [--create] [--json]\n"
        }
        "clipboard" => {
            "USAGE:\n  duckx-cli clipboard copy [<file.duckx>] (--keys k1,k2 | --ref <sel>) [--out <clip.duckxclip>] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]\n  duckx-cli clipboard cut [<file.duckx>] (--keys k1,k2 | --ref <sel>) [--out <clip.duckxclip>] [--save-doc <out.duckx>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]\n  duckx-cli clipboard paste [<file.duckx>] [--from <clip.duckxclip>] [--x <f32>] [--y <f32>] [--offset-x <f32>] [--offset-y <f32>] [--in-place] [--out <out.duckx>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--no-fs | --allow-dir <dir>] [--json]\n  duckx-cli clipboard inspect [--live] [--live-target|--target|-t <id|file>] [--full] [--json]\n"
        }
        "rasterize" => {
            "USAGE:\n  duckx-cli rasterize [<file.duckx>[/<object>]] [--ref <sel> | --keys k1,k2] [--format png|jpeg|webp] [--scale <f32>] [--padding <f32>] [--replace] [--name <str>] [--out <out.duckx>] [--allow-recovery] [--live] [--live-target|--target|-t <id|file>] [--json]\n"
        }
        "ocr" => {
            "USAGE:\n  duckx-cli ocr <image-path> [--engine <auto|openthaiv2|ppocrv6|ocrs|ai>] [--provider <id>] [--model <id>] [--mode <plain|markdown>] [--prompt <text>] [--json]\n"
        }
        "models" => {
            "USAGE:\n  duckx-cli models [--category <ocr|checkpoints|diffusion_models|vae|loras|upscale|vlm|embeddings|custom>] [--root <dir>] [--json]\n"
        }
        "plugins" => {
            "USAGE:\n  duckx-cli plugins <list|install|enable|disable|remove|check|run|run-script|check-builtin|update-builtin|runtime|setup-venv|install-deps> [...] [--json]\n"
        }
        "presets" => "USAGE:\n  duckx-cli presets <list|save|apply|remove> [...] [--json]\n",
        "mcp" => {
            "USAGE:\n  duckx-cli mcp [--file <file.duckx>] [--attach [<auto|id|file>]] [--profile <full|compact>] [--no-images] [--log <path.jsonl>] [--no-fs | --allow-dir <dir>]\n"
        }
        _ => return None,
    };
    Some(text)
}

/// Runs CLI arguments (excluding argv[0]) and returns structured [`CliError`] on failure.
pub fn run_args_structured(args: &[String]) -> Result<String, CliError> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        return Ok(usage().to_string());
    }
    if args[0] == "help" {
        return if let Some(sub) = args.get(1) {
            subcommand_usage(sub).map(str::to_string).ok_or_else(|| {
                CliError::usage(format!("Unknown subcommand `{sub}`\n\n{}", usage()))
            })
        } else {
            Ok(usage().to_string())
        };
    }
    if args.len() >= 2
        && args
            .iter()
            .skip(1)
            .any(|a| matches!(a.as_str(), "-h" | "--help"))
        && let Some(help) = subcommand_usage(&args[0])
    {
        return Ok(help.to_string());
    }
    if matches!(args[0].as_str(), "-V" | "--version") {
        return Ok(format!("duckx-cli {}", env!("CARGO_PKG_VERSION")));
    }
    match args[0].as_str() {
        "init" => cmd_init(&args[1..]),
        "inspect" => cmd_inspect(&args[1..]),
        "spatial" => cmd_spatial(&args[1..]),
        "map" => cmd_map(&args[1..]),
        "flows" => cmd_flows(&args[1..]),
        "lint" => cmd_lint(&args[1..]),
        "get" => cmd_get(&args[1..]),
        "query" => cmd_query(&args[1..]),
        "sockets" => schema_cmd::cmd_sockets(&args[1..]),
        "schema" => schema_cmd::cmd_schema(&args[1..]),
        "exec" => cmd_exec(&args[1..]),
        "image" => cmd_image_dispatch(&args[1..]),
        "import" => cmd_import_dispatch(&args[1..]),
        "export" => cmd_export(&args[1..]),
        "render-node" => cmd_render_node(&args[1..]),
        "ai" => cmd_ai_dispatch(&args[1..]),
        "share" => cmd_share(&args[1..]),
        "clipboard" => cmd_clipboard(&args[1..]),
        "rasterize" => cmd_rasterize(&args[1..]),
        "ocr" => cmd_ocr(&args[1..]),
        "models" => cmd_models(&args[1..]),
        "plugins" => cmd_plugins_dispatch(&args[1..]),
        "presets" => presets_cmd::cmd_presets(&args[1..]),
        "live" => live_client::cmd_live(&args[1..]),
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

#[cfg(feature = "ai")]
fn cmd_ai_dispatch(args: &[String]) -> Result<String, CliError> {
    ai_cmd::cmd_ai(args)
}

#[cfg(not(feature = "ai"))]
fn cmd_ai_dispatch(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`ai` requires the `ai` feature on `duckx-cli`",
    ))
}

#[cfg(feature = "render")]
fn cmd_image_dispatch(args: &[String]) -> Result<String, CliError> {
    image_cmd::cmd_image(args)
}

#[cfg(feature = "plugins")]
fn cmd_import_dispatch(args: &[String]) -> Result<String, CliError> {
    plugins_cmd::cmd_import(args)
}

#[cfg(not(feature = "plugins"))]
fn cmd_import_dispatch(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`import` requires the `plugins` feature on `duckx-cli`",
    ))
}

#[cfg(not(feature = "render"))]
fn cmd_image_dispatch(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`image` requires the `render` feature on `duckx-cli`",
    ))
}

#[cfg(feature = "plugins")]
fn cmd_plugins_dispatch(args: &[String]) -> Result<String, CliError> {
    plugins_cmd::cmd_plugins(args)
}

#[cfg(not(feature = "plugins"))]
fn cmd_plugins_dispatch(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`plugins` requires the `plugins` feature on `duckx-cli`",
    ))
}

pub(crate) fn load_package_from_path(path: &Path) -> Result<LoadedPackage, CliError> {
    let bytes = std::fs::read(path)
        .map_err(|e| CliError::io(format!("Failed to read `{}`: {e}", path.display())))?;
    load_duckx_package(&bytes)
        .map_err(|e| CliError::parse(format!("Failed to parse `{}`: {e}", path.display())))
}

pub(crate) fn recovery_guard_message(path: &Path, recovery: &duckx_core::RecoveryReport) -> String {
    let summary = recovery
        .summary()
        .unwrap_or_else(|| "recovery issues detected".to_string());
    let details: Vec<String> = recovery
        .issues
        .iter()
        .take(3)
        .map(|i| format!("{}: {}", i.code, i.message))
        .collect();
    let detail_str = if details.is_empty() {
        String::new()
    } else {
        format!(" [{}]", details.join("; "))
    };
    format!(
        "Refusing to overwrite `{}` because it opened with recovery abnormalities ({summary}){detail_str}. Overwriting a file opened in recovery mode can drop or wipe fields (often caused by running a stale/older `duckx-cli` binary against a file saved by a newer Duckx Canvas version). Rebuild/update `duckx-cli`, inspect with `duckx-cli inspect \"{}\" --json`, or pass `--allow-recovery` to explicitly save the repaired package.",
        path.display(),
        path.display()
    )
}

pub(crate) const CLI_BACKUP_MAX_KEEP: usize = 20;

fn parse_semver_triplet(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or(raw.trim());
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub(crate) fn is_newer_app_version(file_version: &str, cli_version: &str) -> bool {
    match (
        parse_semver_triplet(file_version),
        parse_semver_triplet(cli_version),
    ) {
        (Some(f), Some(c)) => f > c,
        _ => false,
    }
}

pub(crate) fn version_guard_message(path: &Path, file_version: &str) -> String {
    format!(
        "Refusing to overwrite `{}` because it was saved by Duckx Canvas v{file_version}, which is newer than `duckx-cli` v{}. Writing with an older CLI can strip or corrupt newer fields. Update/rebuild `duckx-cli`, inspect with `duckx-cli inspect \"{}\" --json`, or pass `--allow-recovery` to override explicitly.",
        path.display(),
        env!("CARGO_PKG_VERSION"),
        path.display()
    )
}

pub(crate) fn backup_existing_file_in_dir(
    path: &Path,
    backup_dir: &Path,
    max_keep: usize,
) -> std::io::Result<Option<PathBuf>> {
    if !path.is_file() || max_keep == 0 {
        return Ok(None);
    }
    static BACKUP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    std::fs::create_dir_all(backup_dir)?;
    let stem: String = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let seq = BACKUP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = duckx_core::live::now_epoch_ms();
    let dest = backup_dir.join(format!("{stem}_{ts}_{seq}.duckx"));
    std::fs::copy(path, &dest)?;

    let mut entries: Vec<(std::time::SystemTime, String, PathBuf)> = std::fs::read_dir(backup_dir)?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("duckx") {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            Some((modified, name, p))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old_path) in entries.into_iter().skip(max_keep) {
        let _ = std::fs::remove_file(old_path);
    }
    Ok(Some(dest))
}

pub(crate) fn backup_existing_file_best_effort(path: &Path) {
    if std::env::var_os("DUCKX_NO_CLI_BACKUP").is_some() {
        return;
    }
    let dir = duckx_core::AppPaths::resolve().cli_backups_dir();
    if let Err(err) = backup_existing_file_in_dir(path, &dir, CLI_BACKUP_MAX_KEEP) {
        eprintln!(
            "warning: failed to create CLI backup for `{}`: {err}",
            path.display()
        );
    }
}

pub(crate) fn load_package_for_mutation(
    path: &Path,
    allow_recovery: bool,
) -> Result<LoadedPackage, CliError> {
    let loaded = load_package_from_path(path)?;
    if !allow_recovery {
        if let Some(meta) = &loaded.meta
            && is_newer_app_version(&meta.app_version, env!("CARGO_PKG_VERSION"))
        {
            return Err(CliError::recovery(version_guard_message(
                path,
                &meta.app_version,
            )));
        }
        if loaded.recovery.has_abnormalities() {
            return Err(CliError::recovery(recovery_guard_message(
                path,
                &loaded.recovery,
            )));
        }
    }
    Ok(loaded)
}

fn parse_file_or_ref(raw: &str) -> (PathBuf, Option<String>) {
    match split_duckx_reference(raw) {
        Some((file, selector)) => (PathBuf::from(file), Some(selector.to_string())),
        None => (PathBuf::from(raw), None),
    }
}

fn resolve_ref_or_err(doc: &Document, selector: &str) -> Result<Vec<ObjectId>, CliError> {
    let ids = resolve_object_reference(doc, selector);
    if ids.is_empty() {
        Err(CliError::not_found(format!(
            "No object matching reference `{selector}`"
        )))
    } else {
        Ok(ids)
    }
}

fn filter_flows_for_subtree(doc: &Document, roots: &[ObjectId]) -> Vec<FlowInspect> {
    let keys: HashSet<String> = collect_subtree_ids(doc, roots)
        .into_iter()
        .filter_map(|id| doc.object(id).map(|o| o.key().to_string()))
        .collect();
    inspect_flows(doc)
        .into_iter()
        .filter(|flow| {
            keys.contains(&flow.key)
                || matches!(&flow.from, FlowEndInspect::Object { key, .. } if keys.contains(key))
                || matches!(&flow.to, FlowEndInspect::Object { key, .. } if keys.contains(key))
        })
        .collect()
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    Raster(RasterFormat),
    Svg,
}

#[cfg(feature = "render")]
impl ExportFormat {
    pub(crate) fn as_live_str(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Raster(RasterFormat::Png) => "png",
            Self::Raster(RasterFormat::Jpeg) => "jpeg",
            Self::Raster(RasterFormat::WebP) => "webp",
            Self::Raster(RasterFormat::Bmp) => "bmp",
            Self::Raster(RasterFormat::Tga) => "tga",
            Self::Raster(RasterFormat::Qoi) => "qoi",
            Self::Raster(RasterFormat::Tiff) => "tiff",
        }
    }
}

#[cfg(feature = "render")]
pub(crate) fn export_format_from_path(path: &Path) -> Result<ExportFormat, CliError> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext == "svg" {
        return Ok(ExportFormat::Svg);
    }
    format_from_path(path).map(ExportFormat::Raster)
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
            "Unsupported output format `{}` (expected png, jpg, webp, bmp, tga, qoi, tif/tiff, or svg)",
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
    let mut as_text = false;
    let mut full = false;
    let mut show_sockets = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--text" => as_text = true,
            "--full" => full = true,
            "--sockets" => show_sockets = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `inspect`")));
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
        i += 1;
    }
    if live {
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let selector = path
            .as_ref()
            .and_then(|p| split_duckx_reference(&p.to_string_lossy()).map(|(_, s)| s.to_string()));
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: if as_text {
                    "observe"
                } else if full {
                    "full"
                } else {
                    "summary"
                }
                .to_string(),
                ref_selector: selector,
                tree: false,
                keys: Vec::new(),
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full,
                sockets: show_sockets,
                text: as_text,
                width: None,
                height: None,
            },
        )?;
        if as_text && !as_json {
            return Ok(data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string());
        }
        return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
    }
    let raw_path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `inspect`"))?;
    let (file_path, inline_selector) = parse_file_or_ref(&raw_path.to_string_lossy());
    let loaded = load_package_from_path(&file_path)?;
    if as_text && !as_json {
        let obs_opts = duckx_core::ObserveOptions::default();
        let text = match inline_selector {
            Some(sel) => {
                let roots = resolve_ref_or_err(&loaded.document, &sel)?;
                duckx_core::observe_subtree_text(&loaded.document, &roots, &obs_opts)
            }
            None => duckx_core::observe_document_text(&loaded.document, &obs_opts),
        };
        return Ok(text);
    }
    let opts = InspectOptions {
        include_data: full,
        include_sockets: show_sockets,
    };
    let report = match inline_selector {
        Some(sel) => {
            let roots = resolve_ref_or_err(&loaded.document, &sel)?;
            inspect_subtree_with_options(&loaded.document, &roots, opts)
        }
        None => inspect_document_with_options(&loaded.document, opts),
    };
    if as_json {
        let mut value =
            serde_json::to_value(&report).map_err(|e| CliError::parse(e.to_string()))?;
        if let Some(map) = value.as_object_mut() {
            map.insert(
                "recovery".into(),
                serde_json::to_value(&loaded.recovery)
                    .map_err(|e| CliError::parse(e.to_string()))?,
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
                item.key,
                item.name,
                item.kind,
                item.transform.position[0],
                item.transform.position[1]
            ));
        }
        if !report.flows.is_empty() {
            out.push_str(&format!("flows: {}\n", report.flows.len()));
            for line in flows_text(&report.flows).lines() {
                out.push_str(&format!("  {line}\n"));
            }
        }
        if let Some(summary) = loaded.recovery.summary() {
            out.push_str(&format!("recovery: {summary}\n"));
        }
        Ok(out)
    }
}

fn saved_viewport_bounds(view: Option<&duckx_core::LoadedView>) -> Aabb {
    let mut vp = duckx_core::context::Viewport::new(Vec2::new(1280.0, 720.0));
    match view {
        Some(duckx_core::LoadedView::WorldCenter(sv)) => {
            vp.set_pan(Vec2::new(sv.pan[0], sv.pan[1]));
            vp.set_zoom(sv.zoom);
        }
        Some(duckx_core::LoadedView::LegacyScreenPan { pan, zoom }) => {
            vp.set_from_legacy(Vec2::new(pan[0], pan[1]), *zoom);
        }
        None => {}
    }
    vp.world_bounds()
}

fn cmd_spatial(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut as_json = false;
    let mut in_viewport = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--text" => as_json = false,
            "--in-viewport" => in_viewport = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `spatial`")));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `spatial`",
                    ));
                }
            }
        }
        i += 1;
    }

    if live {
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let selector = path
            .as_ref()
            .and_then(|p| split_duckx_reference(&p.to_string_lossy()).map(|(_, s)| s.to_string()));
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "spatial".to_string(),
                ref_selector: selector,
                tree: false,
                keys: Vec::new(),
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport,
                full: false,
                sockets: false,
                text: !as_json,
                width: None,
                height: None,
            },
        )?;
        if !as_json {
            return Ok(data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string());
        }
        return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
    }

    let raw_path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `spatial`"))?;
    let (file_path, inline_selector) = parse_file_or_ref(&raw_path.to_string_lossy());
    let loaded = load_package_from_path(&file_path)?;
    let opts = duckx_core::SpatialOptions::default();
    let report = match inline_selector {
        Some(sel) => {
            let roots = resolve_ref_or_err(&loaded.document, &sel)?;
            let ids = collect_subtree_ids(&loaded.document, &roots);
            duckx_core::analyze_spatial_ids(&loaded.document, &ids, &opts)
        }
        None if in_viewport => {
            let rect = saved_viewport_bounds(loaded.view.as_ref());
            let ids = loaded.document.query_viewport(rect);
            duckx_core::analyze_spatial_ids(&loaded.document, &ids, &opts)
        }
        None => duckx_core::analyze_spatial(&loaded.document, &opts),
    };
    if as_json {
        serde_json::to_string_pretty(&report).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(report.to_text())
    }
}

fn cmd_map(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut width: Option<usize> = None;
    let mut height: Option<usize> = None;
    let mut in_rect: Option<Aabb> = None;
    let mut in_viewport = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--width`"))?;
                width = Some(
                    v.parse::<usize>()
                        .map_err(|_| CliError::usage(format!("Invalid `--width`: `{v}`")))?,
                );
            }
            "--height" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--height`"))?;
                height = Some(
                    v.parse::<usize>()
                        .map_err(|_| CliError::usage(format!("Invalid `--height`: `{v}`")))?,
                );
            }
            "--in-rect" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--in-rect`"))?;
                in_rect = Some(parse_world_rect(v)?);
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            "--in-viewport" => in_viewport = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{a}` for `map`")));
            }
            a => {
                if path.is_none() {
                    path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `map`",
                    ));
                }
            }
        }
        i += 1;
    }

    if live {
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let selector = path
            .as_ref()
            .and_then(|p| split_duckx_reference(&p.to_string_lossy()).map(|(_, s)| s.to_string()));
        let rect_arr = in_rect.map(|r| [r.min.x, r.min.y, r.width(), r.height()]);
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "map".to_string(),
                ref_selector: selector,
                tree: false,
                keys: Vec::new(),
                kind: None,
                name: None,
                parent: None,
                in_rect: rect_arr,
                in_viewport,
                full: false,
                sockets: false,
                text: true,
                width,
                height,
            },
        )?;
        return Ok(data
            .get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string());
    }

    let raw_path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `map`"))?;
    let (file_path, inline_selector) = parse_file_or_ref(&raw_path.to_string_lossy());
    let loaded = load_package_from_path(&file_path)?;
    let effective_rect =
        in_rect.or_else(|| in_viewport.then(|| saved_viewport_bounds(loaded.view.as_ref())));
    let mut opts = duckx_core::MapOptions {
        frame_rect: effective_rect,
        ..Default::default()
    };
    if let Some(w) = width {
        opts.width = w;
    }
    if let Some(h) = height {
        opts.height = h;
    }
    let out = match inline_selector {
        Some(sel) => {
            let roots = resolve_ref_or_err(&loaded.document, &sel)?;
            let ids = collect_subtree_ids(&loaded.document, &roots);
            duckx_core::render_ascii_map_ids(&loaded.document, &ids, &opts)
        }
        None => duckx_core::render_ascii_map(&loaded.document, &opts),
    };
    Ok(out)
}

fn cmd_flows(args: &[String]) -> Result<String, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut ref_selector: Option<String> = None;
    let mut as_text = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--text" => as_text = true,
            "--json" => as_text = false,
            "--ref" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--ref`"))?;
                ref_selector = Some(v.clone());
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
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
        i += 1;
    }
    if live {
        let target_hint = live_target.or_else(|| {
            path.as_ref().and_then(|p| {
                let s = p.to_string_lossy();
                split_duckx_reference(&s)
                    .map(|(f, _)| f.to_string())
                    .or_else(|| {
                        s.to_ascii_lowercase()
                            .ends_with(".duckx")
                            .then(|| s.into_owned())
                    })
            })
        });
        let selector = ref_selector.or_else(|| {
            path.as_ref().and_then(|p| {
                let s = p.to_string_lossy();
                split_duckx_reference(&s)
                    .map(|(_, sel)| sel.to_string())
                    .or_else(|| {
                        (!s.to_ascii_lowercase().ends_with(".duckx")).then(|| s.into_owned())
                    })
            })
        });
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "flows".to_string(),
                ref_selector: selector,
                tree: false,
                keys: Vec::new(),
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full: false,
                sockets: false,
                text: as_text,
                width: None,
                height: None,
            },
        )?;
        if as_text {
            return Ok(data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string());
        }
        return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
    }
    let raw_path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `flows`"))?;
    let (file_path, inline_selector) = parse_file_or_ref(&raw_path.to_string_lossy());
    let loaded = load_package_from_path(&file_path)?;
    let flows = match ref_selector.or(inline_selector) {
        Some(sel) => {
            let roots = resolve_ref_or_err(&loaded.document, &sel)?;
            filter_flows_for_subtree(&loaded.document, &roots)
        }
        None => inspect_flows(&loaded.document),
    };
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
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut opts = LintOptions::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--strict" => strict = true,
            "--no-overlap" => opts.check_sibling_overlap = false,
            "--no-overflow" => opts.check_frame_overflow = false,
            "--no-text-overflow" => opts.check_text_overflow = false,
            "--no-contrast" => opts.check_contrast = false,
            "--no-flow-crossing" => opts.check_flow_crossing = false,
            "--json" => as_json = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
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
        i += 1;
    }

    if live {
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "lint".to_string(),
                ref_selector: None,
                tree: false,
                keys: Vec::new(),
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full: false,
                sockets: false,
                text: !as_json,
                width: None,
                height: None,
            },
        )?;
        let ok = data
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let formatted = if as_json {
            serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()))?
        } else {
            data.get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if strict && !ok {
            return Err(CliError::lint(formatted));
        }
        return Ok(formatted);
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
    let mut ref_selector: Option<String> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut positional_selectors: Vec<String> = Vec::new();
    let mut include_tree = false;
    let mut show_sockets = false;
    let mut as_json = false;
    let mut as_text = false;
    let mut live = false;
    let mut live_target: Option<String> = None;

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
            "--ref" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--ref`"))?;
                ref_selector = Some(v.clone());
            }
            "--tree" => include_tree = true,
            "--sockets" => show_sockets = true,
            "--text" => as_text = true,
            "--json" => as_json = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `get`")));
            }
            arg => {
                if path.is_none() {
                    let (file_path, inline_sel) = parse_file_or_ref(arg);
                    let looks_like_duckx = file_path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(".duckx")
                        || inline_sel.is_some();
                    if live && !looks_like_duckx {
                        positional_selectors.push(arg.to_string());
                    } else {
                        path = Some(file_path);
                        if let Some(sel) = inline_sel {
                            positional_selectors.push(sel);
                        }
                    }
                } else {
                    positional_selectors.push(arg.to_string());
                }
            }
        }
        i += 1;
    }

    if live {
        let sel = ref_selector
            .or_else(|| positional_selectors.first().cloned())
            .or_else(|| names.first().cloned());
        if sel.is_none() && keys.is_empty() {
            return Err(CliError::usage(
                "Provide `--ref`, `--keys`, `--names`, or a selector for `get --live`",
            ));
        }
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "get".to_string(),
                ref_selector: sel,
                tree: include_tree,
                keys,
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full: true,
                sockets: show_sockets,
                text: as_text && !as_json,
                width: None,
                height: None,
            },
        )?;
        if as_text && !as_json {
            return Ok(data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string());
        }
        return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
    }

    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `get`"))?;
    if let Some(s) = ref_selector {
        positional_selectors.push(s);
    }
    if keys.is_empty() && names.is_empty() && positional_selectors.is_empty() {
        return Err(CliError::usage(
            "Provide `<file.duckx>/<object>`, `--keys`, `--names`, or positional selectors for `get`",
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
        for id in resolve_ref_or_err(doc, sel)? {
            push_id(id);
        }
    }

    if include_tree {
        target_ids = collect_subtree_ids(doc, &target_ids);
    }

    let opts = InspectOptions {
        include_data: true,
        include_sockets: show_sockets,
    };
    let items: Vec<ObjectInspect> = target_ids
        .into_iter()
        .filter_map(|id| inspect_object_with_options(doc, id, opts))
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
    let mut in_viewport = false;
    let mut full = false;
    let mut show_sockets = false;
    let mut as_json = false;
    let mut as_text = false;
    let mut live = false;
    let mut live_target: Option<String> = None;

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
            "--in-viewport" => in_viewport = true,
            "--full" => full = true,
            "--sockets" => show_sockets = true,
            "--text" => as_text = true,
            "--json" => as_json = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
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

    if live {
        let target_hint = live_target.or_else(|| path.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let rect_xywh = in_rect.map(|r| [r.min.x, r.min.y, r.width(), r.height()]);
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "query".to_string(),
                ref_selector: None,
                tree: false,
                keys: Vec::new(),
                kind: kind_filter,
                name: name_filter,
                parent: parent_filter,
                in_rect: rect_xywh,
                in_viewport,
                full,
                sockets: show_sockets,
                text: as_text && !as_json,
                width: None,
                height: None,
            },
        )?;
        if as_text && !as_json {
            return Ok(data
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string());
        }
        if as_json {
            return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
        }
        let Some(items) = data.as_array() else {
            return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
        };
        if items.is_empty() {
            return Ok("No matching objects\n".to_string());
        }
        let mut out = String::new();
        for item in items {
            let key = item
                .get("key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let name = item
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let kind = item
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let pos = item
                .get("transform")
                .and_then(|t| t.get("position"))
                .and_then(serde_json::Value::as_array);
            let (px, py) = match pos.map(Vec::as_slice) {
                Some([x, y, ..]) => (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)),
                _ => (0.0, 0.0),
            };
            out.push_str(&format!("  [{key}] {name} ({kind}) @ ({px:.0}, {py:.0})\n"));
        }
        return Ok(out);
    }

    let path = path.ok_or_else(|| CliError::usage("Missing <file.duckx> for `query`"))?;
    let loaded = load_package_from_path(&path)?;
    let doc = &loaded.document;

    let effective_rect =
        in_rect.or_else(|| in_viewport.then(|| saved_viewport_bounds(loaded.view.as_ref())));
    let candidates = match effective_rect {
        Some(rect) => doc.query_viewport(rect),
        None => doc.stack_order(),
    };

    let opts = InspectOptions {
        include_data: full,
        include_sockets: show_sockets,
    };
    let mut matched = Vec::new();
    for id in candidates {
        let Some(item) = inspect_object_with_options(doc, id, opts) else {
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

pub(crate) fn parse_hex_color(raw: &str) -> Result<Option<Rgba>, CliError> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("transparent") || s.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let hex_owned = if s.starts_with('#') {
        s.to_string()
    } else {
        format!("#{s}")
    };
    Rgba::from_hex(&hex_owned).map(Some).map_err(|_| {
        CliError::usage(format!(
            "Invalid color `{raw}` (expected #RGB, #RGBA, #RRGGBB, #RRGGBBAA, or transparent)"
        ))
    })
}

#[cfg(feature = "render")]
pub(crate) fn resolve_frame_selector(doc: &Document, selector: &str) -> Result<ObjectId, CliError> {
    if let Some(id) = doc.object_by_key(selector) {
        if is_frame(doc, id) {
            return Ok(id);
        }
        return Err(CliError::usage(format!(
            "Object `{selector}` is not a Container"
        )));
    }
    for id in doc.objects_by_name(selector) {
        if is_frame(doc, id) {
            return Ok(id);
        }
    }
    Err(CliError::not_found(format!(
        "No Container matching `{selector}`"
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
    let mut ref_selector: Option<String> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut frame_selector: Option<String> = None;
    let mut scale: Option<f32> = None;
    let mut padding: f32 = 0.0;
    let mut background: Option<Rgba> = None;
    let mut allow_dir: Option<PathBuf> = None;
    let mut live = false;
    let mut live_target: Option<String> = None;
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
            "--ref" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--ref`"))?;
                ref_selector = Some(v.clone());
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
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
            "--container" | "--frame" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--container`"))?;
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

    if out_paths.is_empty() {
        return Err(CliError::usage("Missing `--out <path>` for `export`"));
    }
    if frame_selector.is_some() && !keys.is_empty() {
        return Err(CliError::usage(
            "`--frame` and `--keys` are mutually exclusive",
        ));
    }

    let fs_policy = match allow_dir {
        Some(dir) => FsPolicy::AllowDir(dir),
        None => FsPolicy::Unrestricted,
    };

    if live {
        let (target_hint, inline_selector) = match &input {
            Some(p) => {
                let s = p.to_string_lossy();
                if let Some((f, sel)) = split_duckx_reference(&s) {
                    (
                        live_target.or_else(|| Some(f.to_string())),
                        Some(sel.to_string()),
                    )
                } else {
                    (live_target.or_else(|| Some(s.into_owned())), None)
                }
            }
            None => (live_target, None),
        };
        let selector = ref_selector.or(inline_selector);
        if selector.is_some() && (frame_selector.is_some() || !keys.is_empty()) {
            return Err(CliError::usage(
                "Inline `<file.duckx>/<object>` or `--ref` cannot be combined with `--frame` or `--keys`",
            ));
        }

        let mut validated = Vec::with_capacity(out_paths.len());
        for out_path in &out_paths {
            let format = export_format_from_path(out_path)?;
            if matches!(fs_policy, FsPolicy::AllowDir(_)) {
                fs_policy.check_write(out_path).map_err(CliError::sandbox)?;
            }
            validated.push((out_path.clone(), format));
        }

        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let bg_arr = background.map(|c| [c.r, c.g, c.b, c.a]);
        let mut written: Vec<(PathBuf, u32, u32, usize)> = Vec::with_capacity(validated.len());
        for (out_path, format) in validated {
            let data = live_client::send_live_request(
                &inst,
                duckx_core::live::LiveRequest::Export {
                    ref_selector: selector.clone(),
                    frame: frame_selector.clone(),
                    keys: keys.clone(),
                    format: Some(format.as_live_str().to_string()),
                    scale,
                    padding,
                    background: bg_arr,
                },
            )?;
            let b64 = data
                .get("data_base64")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| CliError::render("Live export response missing `data_base64`"))?;
            let bytes = duckx_core::decode_base64(b64).map_err(CliError::parse)?;
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| {
                    CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
                })?;
            }
            std::fs::write(&out_path, &bytes).map_err(|e| {
                CliError::io(format!("Failed to write `{}`: {e}", out_path.display()))
            })?;
            let width = data
                .get("width")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u32;
            let height = data
                .get("height")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u32;
            written.push((out_path, width, height, bytes.len()));
        }

        if written.len() == 1 {
            let (out_path, width, height, bytes) = written.into_iter().next().expect("one output");
            if as_json {
                return serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "width": width,
                    "height": height,
                    "bytes": bytes,
                    "out": out_path.display().to_string(),
                }))
                .map_err(|e| CliError::parse(e.to_string()));
            }
            return Ok(format!(
                "Exported {}x{} ({} bytes) to {}",
                width,
                height,
                bytes,
                out_path.display()
            ));
        }
        if as_json {
            let outputs: Vec<serde_json::Value> = written
                .iter()
                .map(|(p, width, height, bytes)| {
                    serde_json::json!({
                        "width": width,
                        "height": height,
                        "bytes": bytes,
                        "out": p.display().to_string(),
                    })
                })
                .collect();
            return serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "outputs": outputs,
            }))
            .map_err(|e| CliError::parse(e.to_string()));
        }
        let lines: Vec<String> = written
            .iter()
            .map(|(p, width, height, bytes)| {
                format!(
                    "Exported {}x{} ({} bytes) to {}",
                    width,
                    height,
                    bytes,
                    p.display()
                )
            })
            .collect();
        return Ok(lines.join("\n"));
    }

    let raw_input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `export`"))?;
    let (input, inline_selector) = parse_file_or_ref(&raw_input.to_string_lossy());
    let inline_selector = ref_selector.or(inline_selector);
    if inline_selector.is_some() && (frame_selector.is_some() || !keys.is_empty()) {
        return Err(CliError::usage(
            "Inline `<file.duckx>/<object>` selector cannot be combined with `--frame` or `--keys`",
        ));
    }

    if matches!(fs_policy, FsPolicy::AllowDir(_)) {
        fs_policy.check_read(&input).map_err(CliError::sandbox)?;
    }

    let mut validated = Vec::with_capacity(out_paths.len());
    for out_path in &out_paths {
        let format = export_format_from_path(out_path)?;
        if matches!(fs_policy, FsPolicy::AllowDir(_)) {
            fs_policy.check_write(out_path).map_err(CliError::sandbox)?;
        }
        validated.push((out_path.clone(), format));
    }

    let loaded = load_package_from_path(&input)?;

    let mut target_ids: Vec<ObjectId> = Vec::with_capacity(keys.len());
    if let Some(sel) = &inline_selector {
        target_ids.extend(resolve_ref_or_err(&loaded.document, sel)?);
    } else if let Some(sel) = &frame_selector {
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
    let mut written: Vec<(PathBuf, u32, u32, usize)> = Vec::with_capacity(validated.len());
    for (out_path, format) in validated {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
            })?;
        }
        match format {
            ExportFormat::Svg => {
                let output = duckx_render::export_document_objects_to_svg(
                    &loaded.document,
                    &target_ids,
                    padding,
                    background,
                )
                .map_err(CliError::render)?;
                let byte_len = output.svg.len();
                std::fs::write(&out_path, output.svg.as_bytes()).map_err(|e| {
                    CliError::io(format!("Failed to write `{}`: {e}", out_path.display()))
                })?;
                written.push((
                    out_path,
                    output.width.round().max(1.0) as u32,
                    output.height.round().max(1.0) as u32,
                    byte_len,
                ));
            }
            ExportFormat::Raster(raster_fmt) => {
                let opts = DocumentRasterOptions {
                    format: raster_fmt,
                    extra_fonts: &extra_fonts,
                    scale,
                    padding,
                    background,
                    include_cards_and_frames: true,
                    ..DocumentRasterOptions::default()
                };
                let output = rasterize_document_objects(&loaded.document, &target_ids, &opts)
                    .map_err(CliError::render)?;
                let byte_len = output.encoded_bytes.len();
                std::fs::write(&out_path, &output.encoded_bytes).map_err(|e| {
                    CliError::io(format!("Failed to write `{}`: {e}", out_path.display()))
                })?;
                written.push((out_path, output.pixel_width, output.pixel_height, byte_len));
            }
        }
    }

    if written.len() == 1 {
        let (out_path, width, height, bytes) = written.into_iter().next().expect("one output");
        if as_json {
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "width": width,
                "height": height,
                "bytes": bytes,
                "out": out_path.display().to_string(),
            }))
            .map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(format!(
                "Exported {}x{} ({} bytes) to {}",
                width,
                height,
                bytes,
                out_path.display()
            ))
        }
    } else if as_json {
        let outputs: Vec<serde_json::Value> = written
            .iter()
            .map(|(p, width, height, bytes)| {
                serde_json::json!({
                    "width": width,
                    "height": height,
                    "bytes": bytes,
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
            .map(|(p, width, height, bytes)| {
                format!(
                    "Exported {}x{} ({} bytes) to {}",
                    width,
                    height,
                    bytes,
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
        let refs = resolve_object_reference(doc, sel);
        if let Some(id) = refs
            .iter()
            .copied()
            .find(|&id| {
                matches!(
                    doc.object_payload_ref(id),
                    Some(Payload::Node(n)) if n.kind().is_sink()
                )
            })
            .or_else(|| refs.first().copied())
        {
            return Ok(id);
        }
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
            && node.kind() == duckx_core::NodeKind::ImageOutput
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
    let mut plugins_dir: Option<PathBuf> = None;
    let mut models_dir: Option<PathBuf> = None;
    let mut max_edge: Option<u32> = None;
    let mut live = false;
    let mut live_target: Option<String> = None;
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
            "--max-edge" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--max-edge`"))?;
                let parsed: u32 = v.parse().map_err(|_| {
                    CliError::usage(format!(
                        "Invalid `--max-edge` value `{v}` (expected integer px)"
                    ))
                })?;
                if parsed == 0 {
                    return Err(CliError::usage("`--max-edge` must be > 0"));
                }
                max_edge = Some(parsed.clamp(64, 16384));
            }
            "--plugins-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--plugins-dir`"))?;
                plugins_dir = Some(PathBuf::from(v));
            }
            "--models-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--models-dir`"))?;
                models_dir = Some(PathBuf::from(v));
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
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

    let out_path =
        out_path.ok_or_else(|| CliError::usage("Missing `--out <path>` for `render-node`"))?;
    if live {
        let target_hint = live_target.or_else(|| input.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let requested_format = match format_override {
            Some(fmt) => Some(fmt.as_str().to_string()),
            None if out_path.extension().is_some() => {
                Some(output_format_from_path(&out_path)?.as_str().to_string())
            }
            None => None,
        };
        let data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::RenderNode {
                sink,
                format: requested_format,
                max_edge,
                include_preview: false,
            },
        )?;
        let b64 = data
            .get("data_base64")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| CliError::render("Live render-node response missing `data_base64`"))?;
        let encoded = duckx_core::decode_base64(b64).map_err(CliError::parse)?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
            })?;
        }
        std::fs::write(&out_path, &encoded)
            .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", out_path.display())))?;
        let width = data
            .get("width")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let height = data
            .get("height")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let channels = data
            .get("channels")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(4);
        let fmt_str = data
            .get("format")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("png");
        let sink_key = data
            .get("sink")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        return if as_json {
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "sink": sink_key,
                "format": fmt_str,
                "width": width,
                "height": height,
                "channels": channels,
                "has_alpha": data.get("has_alpha").and_then(serde_json::Value::as_bool).unwrap_or(false),
                "custom_channels": data.get("custom_channels").cloned().unwrap_or_else(|| serde_json::json!([])),
                "bytes": encoded.len(),
                "out": out_path.display().to_string(),
                "epoch": data.get("epoch").cloned().unwrap_or(serde_json::Value::Null),
            }))
            .map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(format!(
                "Rendered live sink {}x{} {} ({} ch, {} bytes) to {}",
                width,
                height,
                fmt_str.to_ascii_uppercase(),
                channels,
                encoded.len(),
                out_path.display()
            ))
        };
    }

    let input = input.ok_or_else(|| CliError::usage("Missing <file.duckx> for `render-node`"))?;
    let loaded = load_package_from_path(&input)?;
    let sink_id = find_sink(&loaded.document, sink.as_deref())?;
    let is_ascii_sink = matches!(
        loaded.document.object_payload(sink_id),
        Some(Payload::Node(node)) if node.kind() == NodeKind::ImageToAscii
    );
    let sink_key = loaded
        .document
        .object(sink_id)
        .map(|o| o.key().to_string())
        .unwrap_or_default();
    let fonts = discover_fonts_near_cwd();
    let resolution = match max_edge {
        Some(px) => EvalResolution::Preview(duckx_core::PreviewResolution::LongEdge(px)),
        None => EvalResolution::Full,
    };
    let Some(snapshot) = NodeEvalSnapshot::capture_with_fonts(
        &loaded.document,
        sink_id,
        resolution,
        None,
        |_| None,
        &fonts,
    ) else {
        return Err(CliError::render(
            "Selected node is not a valid sink (ImageOutput or ImageToAscii)",
        ));
    };
    if is_ascii_sink {
        let ascii_out = {
            #[cfg(feature = "plugins")]
            {
                let py_exec = plugins_cmd::CliPythonNodeExecutor::new(plugins_dir, models_dir);
                let res = duckx_render::eval_ascii_snapshot_blocking(&snapshot, Some(&py_exec));
                py_exec.shutdown();
                res.map_err(CliError::render)?
            }
            #[cfg(not(feature = "plugins"))]
            {
                let _ = (plugins_dir, models_dir);
                duckx_render::eval_ascii_snapshot_blocking(&snapshot, None)
                    .map_err(CliError::render)?
            }
        };
        let plain = ascii_out.to_plain_text();
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
            })?;
        }
        std::fs::write(&out_path, &plain)
            .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", out_path.display())))?;
        return if as_json {
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "sink": sink_key,
                "kind": "image_to_ascii",
                "width": ascii_out.width,
                "height": ascii_out.height,
                "text": plain,
                "out": out_path.display().to_string(),
            }))
            .map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(format!(
                "Rendered ASCII {}x{} to {}",
                ascii_out.width,
                ascii_out.height,
                out_path.display()
            ))
        };
    }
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
    let decoded = {
        #[cfg(feature = "plugins")]
        {
            let py_exec = plugins_cmd::CliPythonNodeExecutor::new(plugins_dir, models_dir);
            let res = eval_snapshot_blocking(&snapshot, Some(&py_exec));
            py_exec.shutdown();
            res.map_err(CliError::render)?
        }
        #[cfg(not(feature = "plugins"))]
        {
            let _ = (plugins_dir, models_dir);
            eval_snapshot_blocking(&snapshot, None).map_err(CliError::render)?
        }
    };
    let encoded = duckx_render::encode_image(
        &decoded,
        format,
        &duckx_render::ImageEncodeOptions::default(),
    )
    .map_err(CliError::render)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| CliError::io(format!("Failed to create `{}`: {e}", parent.display())))?;
    }
    std::fs::write(&out_path, &encoded)
        .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", out_path.display())))?;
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
    let mut commands_inline: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut create = false;
    let mut dry_run = false;
    let mut atomic = false;
    let mut sync_metrics = false;
    let mut critique = false;
    let mut strict = false;
    let mut as_text = false;
    let mut no_fs = false;
    let mut allow_dir: Option<PathBuf> = None;
    let mut render_out: Option<PathBuf> = None;
    let mut render_bg: Option<Rgba> = None;
    let mut render_padding: f32 = 0.0;
    let mut render_scale: Option<f32> = None;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut live_label: Option<String> = None;
    let mut live_agent: Option<String> = None;
    let mut live_color: Option<String> = None;
    let mut live_instant = false;
    let mut allow_recovery = false;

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
            "--commands-json" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--commands-json`"))?;
                commands_inline = Some(v.clone());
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
            "--render-bg" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--render-bg`"))?;
                render_bg = parse_hex_color(v)?;
            }
            "--render-padding" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--render-padding`"))?;
                let parsed: f32 = v.parse().map_err(|_| {
                    CliError::usage(format!("Invalid `--render-padding` value `{v}`"))
                })?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err(CliError::usage(
                        "`--render-padding` must be >= 0 and finite",
                    ));
                }
                render_padding = parsed;
            }
            "--render-scale" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--render-scale`"))?;
                let parsed: f32 = v.parse().map_err(|_| {
                    CliError::usage(format!("Invalid `--render-scale` value `{v}`"))
                })?;
                if !parsed.is_finite() || parsed <= 0.0 {
                    return Err(CliError::usage(
                        "`--render-scale` must be positive and finite",
                    ));
                }
                render_scale = Some(parsed);
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            "--label" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--label`"))?;
                live_label = Some(v.clone());
            }
            "--agent" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--agent`"))?;
                live_agent = Some(v.clone());
            }
            "--color" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--color`"))?;
                live_color = Some(v.clone());
            }
            "--instant" => live_instant = true,
            "--allow-recovery" => allow_recovery = true,
            "--create" => create = true,
            "--dry-run" => dry_run = true,
            "--atomic" => atomic = true,
            "--sync-metrics" => sync_metrics = true,
            "--critique" => critique = true,
            "--strict" => strict = true,
            "--text" => as_text = true,
            "--no-fs" => no_fs = true,
            "--json" => {}
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `exec`")));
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
    {
        let _ = (&render_bg, render_padding, render_scale);
        if render_out.is_some() {
            return Err(CliError::unsupported_feature(
                "`--render` requires the `render` feature on `duckx-cli`",
            ));
        }
    }

    if commands_arg.is_some() && commands_inline.is_some() {
        return Err(CliError::usage(
            "`--commands` and `--commands-json` are mutually exclusive",
        ));
    }
    if commands_arg.is_none() && commands_inline.is_none() {
        return Err(CliError::usage(
            "Missing `--commands <path|inline|->` or `--commands-json <json>` for `exec`",
        ));
    }
    if !live && input.is_none() {
        return Err(CliError::usage("Missing <file.duckx> for `exec`"));
    }
    let out_path = out_path.or_else(|| input.clone());

    let fs_policy = if no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = allow_dir {
        FsPolicy::AllowDir(dir)
    } else {
        FsPolicy::Unrestricted
    };

    let auto_inline_commands = commands_arg.as_deref().is_some_and(|val| {
        let trimmed = val.trim_start();
        val != "-"
            && (trimmed.starts_with('[') || trimmed.starts_with('{'))
            && !Path::new(val).exists()
    });

    if matches!(fs_policy, FsPolicy::AllowDir(_)) {
        if let Some(cmd_path) = commands_arg.as_deref()
            && cmd_path != "-"
            && !auto_inline_commands
        {
            fs_policy
                .check_read(Path::new(cmd_path))
                .map_err(CliError::sandbox)?;
        }
        if !live
            && !dry_run
            && let Some(op) = &out_path
        {
            fs_policy.check_write(op).map_err(CliError::sandbox)?;
        }
        if let Some(rp) = &render_out {
            fs_policy.check_write(rp).map_err(CliError::sandbox)?;
        }
    }

    let raw_json = if let Some(inline) = commands_inline {
        inline
    } else if let Some(cmd_val) = commands_arg {
        if cmd_val == "-" {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| CliError::io(format!("Failed to read stdin: {e}")))?;
            buf
        } else if auto_inline_commands {
            cmd_val
        } else {
            std::fs::read_to_string(&cmd_val)
                .map_err(|e| CliError::io(format!("Failed to read `{cmd_val}`: {e}")))?
        }
    } else {
        unreachable!("checked above");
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

    if live {
        let target_hint = live_target.or_else(|| input.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        #[allow(unused_mut)]
        let mut data = live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Exec {
                commands,
                atomic,
                label: live_label,
                agent_name: live_agent.or_else(|| Some("duckx-cli".to_string())),
                color: live_color,
                instant: live_instant,
                strict,
            },
        )?;
        #[cfg(feature = "render")]
        if let Some(rp) = &render_out {
            let fmt = export_format_from_path(rp)?;
            let bg_arr = render_bg.map(|c| [c.r, c.g, c.b, c.a]);
            let exp = live_client::send_live_request(
                &inst,
                duckx_core::live::LiveRequest::Export {
                    ref_selector: None,
                    frame: None,
                    keys: Vec::new(),
                    format: Some(fmt.as_live_str().to_string()),
                    scale: render_scale,
                    padding: render_padding,
                    background: bg_arr,
                },
            )?;
            let b64 = exp
                .get("data_base64")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| CliError::render("Live export response missing `data_base64`"))?;
            let bytes = duckx_core::decode_base64(b64).map_err(CliError::parse)?;
            if let Some(parent) = rp.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| {
                    CliError::io(format!("Failed to create `{}`: {e}", parent.display()))
                })?;
            }
            std::fs::write(rp, &bytes)
                .map_err(|e| CliError::io(format!("Failed to write `{}`: {e}", rp.display())))?;
            let out_str = rp.display().to_string();
            data["rendered"] = serde_json::json!(&out_str);
            data["render"] = serde_json::json!({
                "out": out_str,
                "width": exp.get("width").and_then(serde_json::Value::as_u64).unwrap_or(0),
                "height": exp.get("height").and_then(serde_json::Value::as_u64).unwrap_or(0),
                "bytes": bytes.len(),
            });
        }
        if as_text {
            let mut text = data
                .get("observation")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("ok")
                .to_string();
            if let Some(crit) = data.get("critique").and_then(serde_json::Value::as_str) {
                text.push('\n');
                text.push_str(crit);
            }
            if let Some(r) = data.get("rendered").and_then(serde_json::Value::as_str) {
                text.push_str(&format!("\nrendered: {r}"));
            }
            return Ok(text);
        }
        return serde_json::to_string_pretty(&data).map_err(|e| CliError::parse(e.to_string()));
    }

    let input = input.expect("checked non-live input");
    let out_path = out_path.unwrap_or_else(|| input.clone());

    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    let saved_view = if create && !input.exists() {
        None
    } else {
        if matches!(fs_policy, FsPolicy::AllowDir(_)) {
            fs_policy.check_read(&input).map_err(CliError::sandbox)?;
        }
        let loaded = if dry_run {
            load_package_from_path(&input)?
        } else {
            load_package_for_mutation(&input, allow_recovery)?
        };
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

    let before_snap = duckx_core::CanvasSnapshot::capture(session.document());
    let (results, aliases) = if atomic || strict {
        session
            .dispatch_batch_atomic_with_policy_and_aliases(
                commands,
                Some("cli".to_string()),
                &fs_policy,
            )
            .map_err(map_exec_err)?
    } else {
        session
            .dispatch_batch_with_policy_and_aliases(commands, &fs_policy)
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

    let lint_report = lint_document(session.document(), &LintOptions::default());
    let critique_text = lint_report.critique_text();

    if strict && !lint_report.findings.is_empty() {
        return Err(CliError::lint(lint_report.summary_text()));
    }

    let observation = duckx_core::observe_delta_text(
        &before_snap,
        session.document(),
        session.epoch(),
        &duckx_core::ObserveOptions::default(),
    );

    if !dry_run {
        let options = SaveOptions {
            view: saved_view,
            selection: session.selection().iter().collect(),
            app_name: Some("duckx-cli".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        backup_existing_file_best_effort(&out_path);
        save_duckx_to_path(&out_path, session.document(), options)
            .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", out_path.display())))?;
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
            scale: render_scale,
            padding: render_padding,
            background: render_bg,
            include_cards_and_frames: true,
            ..DocumentRasterOptions::default()
        };
        let output =
            rasterize_document_objects(session.document(), &[], &opts).map_err(CliError::render)?;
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

    if as_text {
        let mut out = observation;
        if let Some(crit) = critique_text {
            out.push('\n');
            out.push_str(&crit);
        }
        return Ok(out);
    }

    if !critique && !strict && render_info.is_none() {
        return serde_json::to_string_pretty(&results).map_err(|e| CliError::parse(e.to_string()));
    }

    let mut payload = serde_json::json!({
        "ok": true,
        "results": results,
        "observation": observation,
    });
    if !aliases.is_empty() {
        payload["aliases"] = serde_json::Value::Object(duckx_core::batch_aliases_to_json(&aliases));
    }
    if let Some(crit) = critique_text {
        payload["critique"] = serde_json::Value::String(crit);
    }
    if critique || strict {
        payload["lint"] =
            serde_json::to_value(lint_report).map_err(|e| CliError::parse(e.to_string()))?;
    }
    if let Some(ri) = render_info {
        payload["render"] = ri;
    }
    serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
}

#[cfg(not(feature = "ocr"))]
fn cmd_ocr(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`ocr` requires the `ocr` feature on `duckx-cli`",
    ))
}

#[cfg(not(feature = "ocr"))]
fn cmd_models(_args: &[String]) -> Result<String, CliError> {
    Err(CliError::unsupported_feature(
        "`models` requires the `ocr` feature on `duckx-cli`",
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
    let mut allow_recovery = false;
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
            "--allow-recovery" => allow_recovery = true,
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
        let loaded = load_package_for_mutation(&input, allow_recovery)?;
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
    backup_existing_file_best_effort(&out_path);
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
    use duckx_services::ai::{AiConfig, ModelTarget, OcrOutputMode};
    use duckx_services::ocr::{OcrOptions, run_ocr_with_options};

    let mut image_path: Option<PathBuf> = None;
    let mut node_ref: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut allow_recovery = false;
    let mut engine: Option<String> = None;
    let mut provider: Option<String> = None;
    let mut model: Option<String> = None;
    let mut mode: Option<OcrOutputMode> = None;
    let mut prompt: Option<String> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--allow-recovery" => allow_recovery = true,
            "--node" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--node`"))?;
                node_ref = Some(v.clone());
            }
            "--out" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--engine" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--engine`"))?;
                engine = Some(v.to_ascii_lowercase());
            }
            "--provider" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--provider`"))?;
                provider = Some(v.clone());
            }
            "--model" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--model`"))?;
                model = Some(v.clone());
            }
            "--mode" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--mode`"))?;
                let parsed = OcrOutputMode::parse(v).ok_or_else(|| {
                    CliError::usage(format!(
                        "Unknown OCR mode `{v}` (expected `plain` or `markdown`)"
                    ))
                })?;
                mode = Some(parsed);
            }
            "--prompt" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--prompt`"))?;
                prompt = Some(v.clone());
            }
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
        i += 1;
    }

    let image_path = image_path.ok_or_else(|| CliError::usage("Missing <image-path> for `ocr`"))?;
    let ai_config = AiConfig::load();
    let resolve_target = |cfg: &AiConfig,
                          node_engine: Option<duckx_core::OcrNodeEngine>|
     -> Result<ModelTarget, CliError> {
        let eng_str = engine
            .as_deref()
            .or_else(|| node_engine.map(duckx_core::OcrNodeEngine::as_str));
        match eng_str {
            Some("openthaiv2") | Some("openthai") | Some("thai") => {
                Ok(ModelTarget::native_openthaiv2())
            }
            Some("ppocrv6") | Some("ppocr") | Some("pp-ocrv6") => Ok(ModelTarget::native_ppocrv6()),
            Some("ocrs") => Ok(ModelTarget::native_ocrs()),
            Some("local") | Some("native") => Ok(ModelTarget::native_default_ocr()),
            Some("ai") | Some("ai_vision") | Some("vision") | Some("vlm") => {
                Ok(ModelTarget::provider(provider.clone(), model.clone()))
            }
            Some("auto") | None => {
                if provider.is_some() || model.is_some() {
                    Ok(ModelTarget::provider(provider.clone(), model.clone()))
                } else {
                    Ok(cfg.ocr_target())
                }
            }
            Some(other) => Err(CliError::usage(format!(
                "Unknown OCR engine `{other}` (expected `auto`, `openthaiv2`, `ppocrv6`, `ocrs`, or `ai`)"
            ))),
        }
    };

    if let Some(node_sel) = node_ref {
        let loaded = load_package_for_mutation(&image_path, allow_recovery)?;
        let mut session = duckx_core::Session::new(duckx_core::Vec2::new(1280.0, 720.0));
        session.replace_document(loaded.document);
        let node_id = {
            let doc = session.document();
            doc.object_by_key(&node_sel)
                .or_else(|| doc.objects_by_name(&node_sel).into_iter().next())
                .ok_or_else(|| CliError::io(format!("OCR node `{node_sel}` not found")))?
        };
        let Some(duckx_core::Payload::Node(node)) = session.document().object_payload(node_id)
        else {
            return Err(CliError::io(format!("`{node_sel}` is not a node")));
        };
        let duckx_core::NodeParams::ImageToText(ocr_params) = node.params else {
            return Err(CliError::io(format!(
                "`{node_sel}` is not an `image_to_text` node"
            )));
        };
        let target = resolve_target(&ai_config, Some(ocr_params.engine))?;
        let output_mode = mode.unwrap_or(match ocr_params.output_mode {
            duckx_core::OcrNodeOutputMode::Plain => OcrOutputMode::PlainText,
            duckx_core::OcrNodeOutputMode::Markdown => OcrOutputMode::Markdown,
        });
        let custom_prompt = prompt.as_deref().or_else(|| {
            let saved = ai_config.ocr.custom_prompt.trim();
            (!saved.is_empty()).then_some(saved)
        });
        let bytes = read_ocr_node_image_bytes(session.document(), node_id)?;
        let outcome = run_ocr_with_options(
            &bytes,
            &target,
            &ai_config,
            OcrOptions {
                output_mode,
                custom_prompt,
                cancel: None,
                ..Default::default()
            },
        )
        .map_err(CliError::ocr)?;
        let _ = session.exec(duckx_core::SetOcrNodeOutput {
            id: node_id,
            text: outcome.text.clone(),
        });
        let save_dest = out_path.as_deref().unwrap_or(&image_path);
        backup_existing_file_best_effort(save_dest);
        duckx_core::save_duckx_to_path(
            save_dest,
            session.document(),
            duckx_core::SaveOptions::default(),
        )
        .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", save_dest.display())))?;
        return if as_json {
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "node": node_sel,
                "engine": outcome.engine,
                "provider_id": outcome.provider_id,
                "model": outcome.model,
                "text": outcome.text,
                "saved": save_dest.display().to_string(),
            }))
            .map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(outcome.text)
        };
    }

    let target = resolve_target(&ai_config, None)?;

    let bytes = std::fs::read(&image_path)
        .map_err(|e| CliError::io(format!("Failed to read `{}`: {e}", image_path.display())))?;
    let output_mode = mode.unwrap_or(ai_config.ocr.output_mode);
    let custom_prompt = prompt.as_deref().or_else(|| {
        let saved = ai_config.ocr.custom_prompt.trim();
        (!saved.is_empty()).then_some(saved)
    });
    let outcome = run_ocr_with_options(
        &bytes,
        &target,
        &ai_config,
        OcrOptions {
            output_mode,
            custom_prompt,
            cancel: None,
            ..Default::default()
        },
    )
    .map_err(CliError::ocr)?;

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "engine": outcome.engine,
            "provider_id": outcome.provider_id,
            "model": outcome.model,
            "text": outcome.text,
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(outcome.text)
    }
}

#[cfg(feature = "ocr")]
fn read_ocr_node_image_bytes(
    doc: &duckx_core::Document,
    node_id: duckx_core::ObjectId,
) -> Result<Vec<u8>, CliError> {
    use duckx_core::{ImageInputSource, Payload, SocketKey};

    let (from_obj, from_sock) = doc
        .effective_input(node_id, SocketKey::IMAGE)
        .ok_or_else(|| CliError::io("OCR node has no image connected"))?;
    match doc.object_payload(from_obj) {
        Some(Payload::Image(img)) if from_sock == SocketKey::IMAGE => doc
            .asset_bytes(img.asset)
            .map(|b| b.to_vec())
            .ok_or_else(|| CliError::io("Connected image asset is missing")),
        Some(Payload::Node(src_node))
            if from_sock == SocketKey::IMAGE
                && matches!(src_node.params, NodeParams::ImageInput { .. }) =>
        {
            let NodeParams::ImageInput { source } = &src_node.params else {
                unreachable!();
            };
            match ImageInputSource::parse(source) {
                ImageInputSource::Canvas { index, generation } => {
                    let target_id = doc
                        .iter_objects()
                        .find(|(oid, _)| oid.index() == index && oid.generation() == generation)
                        .map(|(oid, _)| oid)
                        .ok_or_else(|| CliError::io("Canvas image source not found"))?;
                    let Some(Payload::Image(img)) = doc.object_payload(target_id) else {
                        return Err(CliError::io("Canvas source is not an image"));
                    };
                    doc.asset_bytes(img.asset)
                        .map(|b| b.to_vec())
                        .ok_or_else(|| CliError::io("Canvas image asset is missing"))
                }
                ImageInputSource::Path(path) => std::fs::read(&path)
                    .map_err(|e| CliError::io(format!("Failed to read `{path}`: {e}"))),
                ImageInputSource::Empty => Err(CliError::io("Image Input node has no source")),
            }
        }
        _ => {
            #[cfg(feature = "render")]
            {
                let snap = duckx_render::NodeEvalSnapshot::capture_for_ocr_with_fonts(
                    doc,
                    node_id,
                    |_| None,
                    &[],
                )
                .ok_or_else(|| CliError::io("Failed to capture upstream graph for OCR"))?;
                let img =
                    duckx_render::eval_snapshot_blocking(&snap, None).map_err(CliError::io)?;
                duckx_render::encode_decoded_asset(&img).map_err(CliError::io)
            }
            #[cfg(not(feature = "render"))]
            {
                Err(CliError::unsupported_feature(
                    "Running OCR on a processed node graph requires the `render` feature on `duckx-cli`",
                ))
            }
        }
    }
}

#[cfg(feature = "ocr")]
fn cmd_models(args: &[String]) -> Result<String, CliError> {
    use duckx_services::ai::AiConfig;
    use duckx_services::models::{ModelCategory, ModelRegistry};

    let mut category: Option<ModelCategory> = None;
    let mut root_override: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => as_json = true,
            "--category" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--category`"))?;
                let parsed = ModelCategory::parse(v).ok_or_else(|| {
                    CliError::usage(format!(
                        "Unknown model category `{v}` (expected ocr, checkpoints, diffusion_models, vae, loras, upscale, vlm, embeddings, or custom)"
                    ))
                })?;
                category = Some(parsed);
            }
            "--root" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value for `--root`"))?;
                root_override = Some(PathBuf::from(v));
            }
            other => {
                return Err(CliError::usage(format!(
                    "Unknown argument `{other}` for `models`"
                )));
            }
        }
        i += 1;
    }

    let ai_config = AiConfig::load();
    let root = root_override.unwrap_or_else(ModelRegistry::default_root_dir);
    let registry = ModelRegistry::scan(root, &ai_config.extra_model_paths);
    let filtered: Vec<_> = match category {
        Some(cat) => registry.by_category(cat).into_iter().cloned().collect(),
        None => registry.entries().to_vec(),
    };

    if as_json {
        serde_json::to_string_pretty(&serde_json::json!({
            "ok": true,
            "root_dir": registry.root_dir,
            "count": filtered.len(),
            "models": filtered,
        }))
        .map_err(|e| CliError::parse(e.to_string()))
    } else if filtered.is_empty() {
        Ok(format!(
            "No local models found under {}",
            registry.root_dir.display()
        ))
    } else {
        let mut lines = Vec::with_capacity(filtered.len());
        for m in filtered {
            lines.push(format!(
                "{}\t{}\t{}B\t{}",
                m.category.as_str(),
                m.id,
                m.size_bytes,
                m.absolute_path.display()
            ));
        }
        Ok(lines.join("\n"))
    }
}

fn cmd_clipboard(args: &[String]) -> Result<String, CliError> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "Missing clipboard subcommand (expected copy, cut, paste, or inspect)",
        ));
    };
    let rest = &args[1..];
    let mut file: Option<PathBuf> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut ref_sel: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut save_doc: Option<PathBuf> = None;
    let mut from_path: Option<PathBuf> = None;
    let mut x: Option<f32> = None;
    let mut y: Option<f32> = None;
    let mut offset_x: Option<f32> = None;
    let mut offset_y: Option<f32> = None;
    let mut in_place = false;
    let mut full = false;
    let mut allow_recovery = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut policy = FsPolicy::Unrestricted;
    let mut as_json = false;

    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--keys" => {
                i += 1;
                let raw = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--keys requires a value"))?;
                for part in raw.split(',') {
                    let t = part.trim();
                    if !t.is_empty() {
                        keys.push(t.to_string());
                    }
                }
            }
            "--ref" => {
                i += 1;
                ref_sel = Some(
                    rest.get(i)
                        .ok_or_else(|| CliError::usage("--ref requires a value"))?
                        .clone(),
                );
            }
            "--out" | "-o" => {
                i += 1;
                out_path = Some(PathBuf::from(
                    rest.get(i)
                        .ok_or_else(|| CliError::usage("--out requires a path"))?,
                ));
            }
            "--save-doc" => {
                i += 1;
                save_doc =
                    Some(PathBuf::from(rest.get(i).ok_or_else(|| {
                        CliError::usage("--save-doc requires a path")
                    })?));
            }
            "--from" => {
                i += 1;
                from_path = Some(PathBuf::from(
                    rest.get(i)
                        .ok_or_else(|| CliError::usage("--from requires a path"))?,
                ));
            }
            "--x" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--x requires a number"))?;
                x = Some(
                    v.parse()
                        .map_err(|_| CliError::usage(format!("invalid --x: {v}")))?,
                );
            }
            "--y" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--y requires a number"))?;
                y = Some(
                    v.parse()
                        .map_err(|_| CliError::usage(format!("invalid --y: {v}")))?,
                );
            }
            "--offset-x" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--offset-x requires a number"))?;
                offset_x = Some(
                    v.parse()
                        .map_err(|_| CliError::usage(format!("invalid --offset-x: {v}")))?,
                );
            }
            "--offset-y" => {
                i += 1;
                let v = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--offset-y requires a number"))?;
                offset_y = Some(
                    v.parse()
                        .map_err(|_| CliError::usage(format!("invalid --offset-y: {v}")))?,
                );
            }
            "--in-place" => in_place = true,
            "--full" => full = true,
            "--allow-recovery" => allow_recovery = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                live = true;
                live_target = Some(
                    rest.get(i)
                        .ok_or_else(|| CliError::usage("--target requires a value"))?
                        .clone(),
                );
            }
            "--no-fs" => policy = FsPolicy::Disabled,
            "--allow-dir" => {
                i += 1;
                let d = rest
                    .get(i)
                    .ok_or_else(|| CliError::usage("--allow-dir requires a directory"))?;
                policy = FsPolicy::AllowDir(PathBuf::from(d));
            }
            "--json" => as_json = true,
            other if !other.starts_with('-') && file.is_none() => {
                file = Some(PathBuf::from(other));
            }
            other => {
                return Err(CliError::usage(format!(
                    "Unknown clipboard option: {other}"
                )));
            }
        }
        i += 1;
    }

    if let Some(sel) = ref_sel {
        keys.push(sel);
    }

    match sub {
        "inspect" => {
            if !live {
                return Err(CliError::usage(
                    "`duckx-cli clipboard inspect` requires `--live` (no persistent headless clipboard exists across CLI processes)",
                ));
            }
            let inst = duckx_core::live::resolve_live_instance(live_target.as_deref())
                .map_err(CliError::not_found)?;
            let data = live_client::send_live_request(
                &inst,
                duckx_core::LiveRequest::Inspect {
                    mode: "clipboard".to_string(),
                    ref_selector: None,
                    tree: false,
                    keys: Vec::new(),
                    kind: None,
                    name: None,
                    parent: None,
                    in_rect: None,
                    in_viewport: false,
                    full,
                    sockets: false,
                    text: false,
                    width: None,
                    height: None,
                },
            )?;
            if as_json {
                Ok(serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string()))
            } else {
                Ok(data.to_string())
            }
        }
        "copy" | "cut" => {
            if keys.is_empty() {
                return Err(CliError::usage(format!(
                    "`clipboard {sub}` requires `--keys` or `--ref`"
                )));
            }
            let out_str = out_path.as_ref().map(|p| p.display().to_string());
            let cmd = if sub == "copy" {
                duckx_core::Command::CopyByKeys {
                    keys,
                    out_path: out_str,
                }
            } else {
                duckx_core::Command::CutByKeys {
                    keys,
                    out_path: out_str,
                }
            };
            if live {
                let inst = duckx_core::live::resolve_live_instance(live_target.as_deref())
                    .map_err(CliError::not_found)?;
                let data = live_client::send_live_request(
                    &inst,
                    duckx_core::LiveRequest::Exec {
                        commands: vec![cmd],
                        atomic: true,
                        label: Some(format!("Clipboard {sub}")),
                        agent_name: None,
                        color: None,
                        instant: false,
                        strict: false,
                    },
                )?;
                return if as_json {
                    Ok(serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string()))
                } else {
                    Ok(data.to_string())
                };
            }
            let doc_path = file.ok_or_else(|| {
                CliError::usage(format!(
                    "`clipboard {sub}` requires `<file.duckx>` unless `--live` is passed"
                ))
            })?;
            if sub == "copy" && out_path.is_none() && !as_json {
                return Err(CliError::usage(
                    "`clipboard copy` in file mode requires `--out <clip.duckxclip>` or `--json`",
                ));
            }
            let mut session = if sub == "cut" {
                let loaded = load_package_for_mutation(&doc_path, allow_recovery)?;
                let mut s = Session::new(Vec2::new(1280.0, 720.0));
                s.replace_document(loaded.document);
                s
            } else {
                let bytes = std::fs::read(&doc_path)
                    .map_err(|e| CliError::io(format!("read `{}`: {e}", doc_path.display())))?;
                let loaded = duckx_core::load_duckx_package(&bytes)
                    .map_err(|e| CliError::io(format!("load `{}`: {e}", doc_path.display())))?;
                let mut s = Session::new(Vec2::new(1280.0, 720.0));
                s.replace_document(loaded.document);
                s
            };
            let res = session
                .dispatch_command_with_policy(cmd, &policy)
                .map_err(CliError::exec)?;
            let count = match res {
                duckx_core::CommandResult::Affected { count } => count,
                _ => 0,
            };
            if sub == "cut" {
                let target_doc = save_doc.unwrap_or_else(|| doc_path.clone());
                backup_existing_file_best_effort(&target_doc);
                duckx_core::save_duckx_to_path(
                    &target_doc,
                    session.document(),
                    duckx_core::SaveOptions::default(),
                )
                .map_err(|e| CliError::io(format!("save `{}`: {e}", target_doc.display())))?;
            }
            let mut out = duckx_core::inspect_clipboard_json(
                session.clipboard(),
                sub == "copy" && out_path.is_none(),
            );
            out["ok"] = serde_json::json!(true);
            out["action"] = serde_json::json!(sub);
            out["count"] = serde_json::json!(count);
            if let Some(p) = out_path {
                out["out"] = serde_json::json!(p.display().to_string());
            }
            if as_json {
                Ok(serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()))
            } else {
                Ok(format!("{sub} {count} object(s)"))
            }
        }
        "paste" => {
            let from_str = from_path.as_ref().map(|p| p.display().to_string());
            let cmd = duckx_core::Command::Paste {
                x,
                y,
                offset_x,
                offset_y,
                in_place,
                from_path: from_str,
                bundle_base64: None,
                as_ref: None,
            };
            if live {
                let inst = duckx_core::live::resolve_live_instance(live_target.as_deref())
                    .map_err(CliError::not_found)?;
                let data = live_client::send_live_request(
                    &inst,
                    duckx_core::LiveRequest::Exec {
                        commands: vec![cmd],
                        atomic: true,
                        label: Some("Clipboard paste".to_string()),
                        agent_name: None,
                        color: None,
                        instant: false,
                        strict: false,
                    },
                )?;
                return if as_json {
                    Ok(serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string()))
                } else {
                    Ok(data.to_string())
                };
            }
            let doc_path = file.ok_or_else(|| {
                CliError::usage(
                    "`clipboard paste` requires `<file.duckx>` unless `--live` is passed",
                )
            })?;
            if from_path.is_none() {
                return Err(CliError::usage(
                    "`clipboard paste` in file mode requires `--from <clip.duckxclip>`",
                ));
            }
            let loaded = load_package_for_mutation(&doc_path, allow_recovery)?;
            let mut session = Session::new(Vec2::new(1280.0, 720.0));
            session.replace_document(loaded.document);
            let res = session
                .dispatch_command_with_policy(cmd, &policy)
                .map_err(CliError::exec)?;
            let pasted_keys = match res {
                duckx_core::CommandResult::ObjectsCreated { keys } => keys,
                _ => Vec::new(),
            };
            let target_doc = out_path.unwrap_or_else(|| doc_path.clone());
            backup_existing_file_best_effort(&target_doc);
            duckx_core::save_duckx_to_path(
                &target_doc,
                session.document(),
                duckx_core::SaveOptions::default(),
            )
            .map_err(|e| CliError::io(format!("save `{}`: {e}", target_doc.display())))?;
            let out = serde_json::json!({
                "ok": true,
                "action": "paste",
                "pasted_keys": pasted_keys,
                "file": target_doc.display().to_string(),
            });
            if as_json {
                Ok(serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()))
            } else {
                Ok(format!("pasted {} object(s)", pasted_keys.len()))
            }
        }
        other => Err(CliError::usage(format!(
            "Unknown clipboard subcommand `{other}` (expected copy, cut, paste, or inspect)"
        ))),
    }
}

fn cmd_rasterize(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut ref_sel: Option<String> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut format_str = "png".to_string();
    let mut scale: f32 = 2.0;
    let mut padding: f32 = 0.0;
    let mut replace = false;
    let mut custom_name: Option<String> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut allow_recovery = false;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ref" => {
                i += 1;
                ref_sel = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--ref requires a selector"))?
                        .clone(),
                );
            }
            "--keys" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("--keys requires a comma-separated list"))?;
                for part in raw.split(',') {
                    let t = part.trim();
                    if !t.is_empty() {
                        keys.push(t.to_string());
                    }
                }
            }
            "--format" | "-f" => {
                i += 1;
                format_str = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("--format requires png|jpeg|webp"))?
                    .trim()
                    .to_ascii_lowercase();
            }
            "--scale" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("--scale requires a number"))?;
                scale = v
                    .parse::<f32>()
                    .map_err(|_| CliError::usage(format!("invalid --scale: {v}")))?
                    .clamp(0.25, 8.0);
            }
            "--padding" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("--padding requires a number"))?;
                padding = v
                    .parse::<f32>()
                    .map_err(|_| CliError::usage(format!("invalid --padding: {v}")))?
                    .clamp(0.0, 512.0);
            }
            "--replace" => replace = true,
            "--name" => {
                i += 1;
                custom_name = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--name requires a value"))?
                        .clone(),
                );
            }
            "--out" | "-o" => {
                i += 1;
                out_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--out requires a path"))?,
                ));
            }
            "--allow-recovery" => allow_recovery = true,
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                live = true;
                live_target = Some(
                    args.get(i)
                        .ok_or_else(|| CliError::usage("--target requires a value"))?
                        .clone(),
                );
            }
            "--json" => as_json = true,
            other if !other.starts_with('-') && file.is_none() => {
                file = Some(PathBuf::from(other));
            }
            other => {
                return Err(CliError::usage(format!(
                    "Unknown rasterize option: {other}"
                )));
            }
        }
        i += 1;
    }

    if !matches!(format_str.as_str(), "png" | "jpeg" | "jpg" | "webp") {
        return Err(CliError::usage(format!(
            "Unsupported --format `{format_str}` (expected png, jpeg, or webp)"
        )));
    }
    let canonical_fmt = if format_str == "jpg" {
        "jpeg"
    } else {
        format_str.as_str()
    };

    if live {
        let inline_split = file.as_ref().and_then(|p| {
            split_duckx_reference(&p.to_string_lossy()).map(|(f, s)| (f.to_string(), s.to_string()))
        });
        let (target_hint, effective_ref) = if let Some((f, s)) = inline_split {
            (live_target.or(Some(f)), ref_sel.or(Some(s)))
        } else {
            (
                live_target.or_else(|| file.as_ref().map(|p| p.display().to_string())),
                ref_sel,
            )
        };
        if effective_ref.is_none() && keys.is_empty() {
            return Err(CliError::usage(
                "`rasterize --live` requires `<file.duckx>/<object>`, `--ref`, or `--keys`",
            ));
        }
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;

        let items_val = live_client::send_live_request(
            &inst,
            duckx_core::LiveRequest::Inspect {
                mode: "get".to_string(),
                ref_selector: effective_ref.clone(),
                tree: false,
                keys: keys.clone(),
                kind: None,
                name: None,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full: false,
                sockets: false,
                text: false,
                width: None,
                height: None,
            },
        )?;
        let Some(items) = items_val.as_array() else {
            return Err(CliError::exec("Live inspect returned unexpected format"));
        };
        if items.is_empty() {
            return Err(CliError::not_found("No matching objects found"));
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut target_keys = Vec::new();
        let mut common_parent: Option<Option<String>> = None;
        let mut first_name = String::new();
        for item in items {
            if let Some(k) = item.get("key").and_then(serde_json::Value::as_str) {
                target_keys.push(k.to_string());
            }
            if first_name.is_empty()
                && let Some(n) = item.get("name").and_then(serde_json::Value::as_str)
            {
                first_name = n.to_string();
            }
            let pk = item
                .get("parent_key")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            match &common_parent {
                None => common_parent = Some(pk),
                Some(prev) if *prev != pk => common_parent = Some(None),
                _ => {}
            }
            if let Some(b) = item.get("bounds").and_then(serde_json::Value::as_array)
                && b.len() == 4
            {
                let x0 = b[0].as_f64().unwrap_or(0.0) as f32;
                let y0 = b[1].as_f64().unwrap_or(0.0) as f32;
                let x1 = b[2].as_f64().unwrap_or(x0 as f64) as f32;
                let y1 = b[3].as_f64().unwrap_or(y0 as f64) as f32;
                min_x = min_x.min(x0);
                min_y = min_y.min(y0);
                max_x = max_x.max(x1);
                max_y = max_y.max(y1);
            }
        }
        let world_w = (max_x - min_x).max(1.0);
        let world_h = (max_y - min_y).max(1.0);
        let export_val = live_client::send_live_request(
            &inst,
            duckx_core::LiveRequest::Export {
                ref_selector: None,
                frame: None,
                keys: target_keys.clone(),
                format: Some(canonical_fmt.to_string()),
                scale: Some(scale),
                padding,
                background: None,
            },
        )?;
        let Some(data_b64) = export_val
            .get("data_base64")
            .and_then(serde_json::Value::as_str)
        else {
            return Err(CliError::exec("Live export did not return data_base64"));
        };
        let pixel_width = export_val
            .get("width")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let pixel_height = export_val
            .get("height")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let byte_len = export_val
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);

        let img_name = custom_name.unwrap_or_else(|| {
            let base = if first_name.trim().is_empty() {
                "Rasterized"
            } else {
                first_name.trim()
            };
            format!("{base} ({})", canonical_fmt.to_ascii_uppercase())
        });
        let place_x = if replace { min_x } else { max_x + 24.0 };
        let place_y = min_y;
        let parent_key = common_parent.flatten();

        let mut cmd_list = vec![serde_json::json!({
            "cmd": "add_image",
            "name": img_name,
            "bytes_base64": data_b64,
            "x": place_x,
            "y": place_y,
            "width": world_w,
            "height": world_h,
            "parent_key": parent_key,
            "as": "raster_img",
        })];
        if replace {
            cmd_list.push(serde_json::json!({
                "cmd": "delete_by_keys",
                "keys": target_keys,
            }));
        }
        let commands: Vec<duckx_core::Command> =
            serde_json::from_value(serde_json::Value::Array(cmd_list))
                .map_err(|e| CliError::exec(format!("build rasterize command: {e}")))?;
        let exec_res = live_client::send_live_request(
            &inst,
            duckx_core::LiveRequest::Exec {
                commands,
                atomic: true,
                label: Some(format!(
                    "Rasterize to {}",
                    canonical_fmt.to_ascii_uppercase()
                )),
                agent_name: None,
                color: None,
                instant: false,
                strict: false,
            },
        )?;
        let created_key = exec_res
            .pointer("/aliases/raster_img")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let out = serde_json::json!({
            "ok": true,
            "key": created_key,
            "name": img_name,
            "format": canonical_fmt,
            "pixel_width": pixel_width,
            "pixel_height": pixel_height,
            "world_size": [world_w, world_h],
            "position": [place_x, place_y],
            "bytes": byte_len,
            "replaced": replace,
        });
        return if as_json {
            Ok(serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()))
        } else {
            Ok(format!(
                "rasterized `{img_name}` ({pixel_width}x{pixel_height}, {byte_len} bytes) -> {created_key}"
            ))
        };
    }

    #[cfg(not(feature = "render"))]
    {
        let _ = (
            ref_sel,
            keys,
            scale,
            padding,
            replace,
            custom_name,
            out_path,
            allow_recovery,
            as_json,
        );
        Err(CliError::usage(
            "`duckx-cli rasterize` in file mode requires the `render` feature (or pass `--live`)",
        ))
    }

    #[cfg(feature = "render")]
    {
        let raw_file =
            file.ok_or_else(|| CliError::usage("`rasterize` requires `<file.duckx>` or `--live`"))?;
        let (doc_path, inline_sel) = parse_file_or_ref(&raw_file.to_string_lossy());
        let effective_ref = ref_sel.or(inline_sel);
        let loaded = load_package_for_mutation(&doc_path, allow_recovery)?;
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        session.replace_document(loaded.document);

        let doc = session.document();
        let mut raw_ids = Vec::new();
        if let Some(sel) = effective_ref.as_deref() {
            raw_ids.extend(resolve_ref_or_err(doc, sel)?);
        }
        for k in &keys {
            if let Some(id) = doc.object_by_key(k) {
                raw_ids.push(id);
            } else {
                raw_ids.extend(resolve_ref_or_err(doc, k)?);
            }
        }
        if raw_ids.is_empty() {
            return Err(CliError::usage(
                "`rasterize` requires `<file.duckx>/<object>`, `--ref`, or `--keys`",
            ));
        }
        let target_ids = duckx_render::resolve_rasterize_ids(doc, raw_ids);
        let raster_fmt = match canonical_fmt {
            "jpeg" => duckx_render::RasterFormat::Jpeg,
            "webp" => duckx_render::RasterFormat::WebP,
            _ => duckx_render::RasterFormat::Png,
        };
        let opts = duckx_render::DocumentRasterOptions {
            format: raster_fmt,
            extra_fonts: &[],
            scale: Some(scale),
            padding,
            background: None,
            include_cards_and_frames: true,
            ..duckx_render::DocumentRasterOptions::default()
        };
        let collected = duckx_render::collect_document_raster_items_for_export(
            doc,
            &target_ids,
            &opts,
            |asset| {
                doc.asset_bytes(asset)
                    .and_then(|bytes| duckx_render::decode_image_bytes(&bytes).ok())
            },
        )
        .map_err(CliError::exec)?;
        let output = duckx_render::rasterize_items_with_options(
            &collected.items,
            raster_fmt,
            &[],
            &duckx_render::RasterCompositeOptions {
                scale: Some(scale),
                padding,
                background: None,
            },
        )
        .map_err(CliError::exec)?;
        let width = output.world_bounds.width().max(1.0);
        let height = output.world_bounds.height().max(1.0);
        let pixel_width = output.pixel_width;
        let pixel_height = output.pixel_height;
        let byte_len = output.encoded_bytes.len();
        let name_refs: Vec<&str> = collected.names.iter().map(String::as_str).collect();
        let img_name = custom_name
            .unwrap_or_else(|| duckx_render::rasterize_output_name(&name_refs, raster_fmt));
        let transform = duckx_core::Transform2D {
            translation: if replace {
                Vec2::new(output.world_bounds.min.x, output.world_bounds.min.y)
            } else {
                Vec2::new(output.world_bounds.max.x + 24.0, output.world_bounds.min.y)
            },
            rotation: 0.0,
            scale: Vec2::new(1.0, 1.0),
        };
        let parent = collected.common_parent;
        let created_id = if replace {
            match session.exec(duckx_core::ops::ReplaceObjectsWithImage {
                name: img_name.clone(),
                width,
                height,
                bytes: output.encoded_bytes,
                transform,
                parent,
                remove_ids: target_ids,
            }) {
                duckx_core::ops::OpResult::Done(id) => id,
                duckx_core::ops::OpResult::Rejected(r) => {
                    return Err(CliError::exec(format!("replace rejected: {r:?}")));
                }
            }
        } else {
            match session.exec(duckx_core::ops::AddObject {
                name: img_name.clone(),
                object: duckx_core::ops::NewObject::Image {
                    width,
                    height,
                    bytes: output.encoded_bytes,
                },
                transform,
                parent,
            }) {
                duckx_core::ops::OpResult::Done(id) => id,
                duckx_core::ops::OpResult::Rejected(r) => {
                    return Err(CliError::exec(format!("add_image rejected: {r:?}")));
                }
            }
        };
        let created_key = session
            .document()
            .object(created_id)
            .map(|o| o.key().to_string())
            .unwrap_or_default();
        let target_doc = out_path.unwrap_or_else(|| doc_path.clone());
        backup_existing_file_best_effort(&target_doc);
        duckx_core::save_duckx_to_path(
            &target_doc,
            session.document(),
            duckx_core::SaveOptions::default(),
        )
        .map_err(|e| CliError::io(format!("save `{}`: {e}", target_doc.display())))?;
        let out = serde_json::json!({
            "ok": true,
            "key": created_key,
            "name": img_name,
            "format": canonical_fmt,
            "pixel_width": pixel_width,
            "pixel_height": pixel_height,
            "world_size": [width, height],
            "bytes": byte_len,
            "replaced": replace,
            "file": target_doc.display().to_string(),
        });
        if as_json {
            Ok(serde_json::to_string_pretty(&out).unwrap_or_else(|_| out.to_string()))
        } else {
            Ok(format!(
                "rasterized `{img_name}` ({pixel_width}x{pixel_height}, {byte_len} bytes) -> {created_key}"
            ))
        }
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

    #[test]
    fn cli_object_reference_reads_target_without_full_scan() {
        let dir = temp_dir("obj_ref");
        let doc_path = dir.join("board.duckx");
        let cmd_path = dir.join("cmds.json");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();
        std::fs::write(
            &cmd_path,
            serde_json::json!([
                {"cmd":"add_frame","name":"Header Card","x":0,"y":0,"width":300,"height":100,"as":"hdr"},
                {"cmd":"add_text","name":"Title","text":"Hello","parent_key":"$hdr","x":20,"y":20,"as":"title"},
                {"cmd":"add_rect","name":"Other","x":600,"y":0,"width":100,"height":100,"as":"other"},
                {"cmd":"add_rect","name":"Extra","x":900,"y":0,"width":100,"height":100,"as":"extra"},
                {"cmd":"add_flow","from":{"key":"$hdr"},"to":{"key":"$other"},"label":"leads_to"},
                {"cmd":"add_flow","from":{"key":"$other"},"to":{"key":"$extra"},"label":"unrelated"}
            ])
            .to_string(),
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
        ])
        .expect("exec obj_ref");

        let ref_hdr = format!("{}/Header Card", doc_path.display());
        let ref_title = format!("{}/Header Card/Title", doc_path.display());

        let got = run_args(&["get".into(), ref_hdr.clone(), "--json".into()]).unwrap();
        let got_arr: Vec<serde_json::Value> = serde_json::from_str(&got).unwrap();
        assert_eq!(got_arr.len(), 1);
        assert_eq!(got_arr[0]["name"], "Header Card");

        let tree = run_args(&[
            "get".into(),
            ref_hdr.clone(),
            "--tree".into(),
            "--json".into(),
        ])
        .unwrap();
        let tree_arr: Vec<serde_json::Value> = serde_json::from_str(&tree).unwrap();
        assert_eq!(tree_arr.len(), 2);

        let nested = run_args(&["get".into(), ref_title, "--json".into()]).unwrap();
        let nested_arr: Vec<serde_json::Value> = serde_json::from_str(&nested).unwrap();
        assert_eq!(nested_arr.len(), 1);
        assert_eq!(nested_arr[0]["name"], "Title");

        let inspected = run_args(&[
            "inspect".into(),
            ref_hdr.clone(),
            "--full".into(),
            "--json".into(),
        ])
        .unwrap();
        let insp: serde_json::Value = serde_json::from_str(&inspected).unwrap();
        assert_eq!(insp["objects"], 2);
        assert_eq!(insp["flows"].as_array().unwrap().len(), 1);
        assert_eq!(insp["flows"][0]["label"], "leads_to");

        let flows = run_args(&["flows".into(), ref_hdr, "--text".into()]).unwrap();
        assert!(flows.contains("\"leads_to\""), "{flows}");
        assert!(!flows.contains("\"unrelated\""), "{flows}");

        let _ = std::fs::remove_dir_all(&dir);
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
    fn cli_creates_renders_and_shares_white_mono_and_film_grain_noise() {
        let dir = temp_dir("noise_3pack");
        let doc_path = dir.join("pack.duckx");
        let cmd_path = dir.join("pack.json");
        let out_white = dir.join("white.png");
        let out_mono = dir.join("mono.png");
        let out_grain = dir.join("grain.png");

        std::fs::write(&doc_path, save_duckx(&Document::new()).unwrap()).unwrap();
        std::fs::write(
            &cmd_path,
            r#"[
                { "cmd": "add_node", "name": "White Noise (RGB)", "kind": "noise", "x": 0, "y": 0, "params": { "kind": "white", "fractal": "single", "octaves": 1, "scale": 32.0, "seed": 1, "color_mode": "rgb", "width": 32, "height": 32 }, "as": "w" },
                { "cmd": "add_node", "name": "Monochrome Noise", "kind": "noise", "x": 320, "y": 0, "params": { "kind": "gaussian", "fractal": "single", "octaves": 1, "scale": 32.0, "seed": 2, "color_mode": "grayscale", "width": 32, "height": 32 }, "as": "m" },
                { "cmd": "add_node", "name": "Film Grain", "kind": "noise", "x": 640, "y": 0, "params": { "kind": "film_grain", "fractal": "fbm", "octaves": 3, "scale": 16.0, "lacunarity": 2.3, "persistence": 0.55, "seed": 3, "contrast": 0.75, "color_mode": "grayscale", "width": 32, "height": 32 }, "as": "g" },
                { "cmd": "add_node", "name": "OutWhite", "kind": "image_output", "as": "ow" },
                { "cmd": "add_node", "name": "OutMono", "kind": "image_output", "as": "om" },
                { "cmd": "add_node", "name": "OutGrain", "kind": "image_output", "as": "og" },
                { "cmd": "connect_by_keys", "from_key": "$w", "from_socket": "image", "to_key": "$ow", "to_socket": "image" },
                { "cmd": "connect_by_keys", "from_key": "$m", "from_socket": "image", "to_key": "$om", "to_socket": "image" },
                { "cmd": "connect_by_keys", "from_key": "$g", "from_socket": "image", "to_key": "$og", "to_socket": "image" }
            ]"#,
        )
        .unwrap();

        let _ = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmd_path.display().to_string(),
            "--atomic".into(),
            "--json".into(),
        ])
        .expect("exec noise 3-pack");

        for (sink, out) in [
            ("OutWhite", &out_white),
            ("OutMono", &out_mono),
            ("OutGrain", &out_grain),
        ] {
            let rendered = run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                sink.into(),
                "--out".into(),
                out.display().to_string(),
                "--json".into(),
            ])
            .expect("render noise sink");
            let v: serde_json::Value = serde_json::from_str(&rendered).unwrap();
            assert_eq!(v["ok"], true);
            assert_eq!(v["width"], 32);
            assert_eq!(v["height"], 32);
            assert!(std::fs::read(out).unwrap().starts_with(b"\x89PNG"));
        }

        let encoded = run_args(&[
            "share".into(),
            "encode".into(),
            doc_path.display().to_string(),
            "--all".into(),
            "--json".into(),
        ])
        .expect("share encode");
        let enc: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        let code = enc["code"].as_str().expect("share code").to_string();

        let decoded = run_args(&["share".into(), "decode".into(), code, "--json".into()])
            .expect("share decode");
        let dec: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(dec["node_count"], 6);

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
        let decoded_tif =
            duckx_render::decode_image_bytes(&std::fs::read(&out_tif).unwrap()).unwrap();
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
        let decoded_exr =
            duckx_render::decode_image_bytes(&std::fs::read(&out_exr).unwrap()).unwrap();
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
        assert!(
            std::fs::read(&out_jpg)
                .unwrap()
                .starts_with(&[0xFF, 0xD8, 0xFF])
        );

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
        let err =
            run_args_structured(&["init".into(), doc_path.display().to_string()]).unwrap_err();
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
        assert_eq!(schema_val["payload_kinds"].as_array().unwrap().len(), 21);
        assert!(schema_val["commands"].as_array().unwrap().len() >= 45);

        let kind_schema =
            run_args(&["schema".into(), "--kind".into(), "node:levels".into()]).unwrap();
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
        assert!(loaded.document.objects_by_name("RenamedVal").len() == 1);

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
        let px_before =
            duckx_render::decode_image_bytes(&std::fs::read(&out_before).unwrap()).unwrap();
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
        let px_after =
            duckx_render::decode_image_bytes(&std::fs::read(&out_after).unwrap()).unwrap();
        assert_eq!(&px_after.rgba[..4], &[200, 0, 0, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_set_comic_panel_fill_persists_and_inspects() {
        let dir = temp_dir("comic_panel_fill");
        let doc_path = dir.join("comic.duckx");
        let cmd_path = dir.join("cmds.json");

        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();
        std::fs::write(
            &cmd_path,
            serde_json::json!([
                {
                    "cmd": "add_object",
                    "name": "Comic",
                    "kind": "comic_grid",
                    "data": {
                        "fill": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
                        "root": {
                            "type": "cut",
                            "id": 1,
                            "vertical": true,
                            "angle_deg": 0.0,
                            "t": 0.5,
                            "left": { "type": "leaf", "id": 2 },
                            "right": { "type": "leaf", "id": 3 }
                        },
                        "next_node_id": 4
                    },
                    "as": "comic"
                },
                {
                    "cmd": "set_comic_panel_fill",
                    "key": "$comic",
                    "leaf_id": 2,
                    "fill": { "r": 0.8, "g": 0.2, "b": 0.1, "a": 1.0 }
                }
            ])
            .to_string(),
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

        let out = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--full".into(),
            "--json".into(),
        ])
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        let comic = parsed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["kind"] == "comic_grid")
            .expect("comic_grid item");
        assert!(comic["data"]["root"]["left"]["fill"].is_object());
        assert!(comic["data"]["root"]["right"]["fill"].is_null());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_extended_blend_modes() {
        let dir = temp_dir("render_node_extended_blend_modes");
        let doc_path = dir.join("extended_blend.duckx");
        let cmd_path = dir.join("graph.json");

        let cases = [
            (
                "difference",
                [180u8, 120, 60],
                [100u8, 200, 20],
                [80u8, 80, 40],
            ),
            (
                "linear_dodge",
                [180u8, 120, 60],
                [100u8, 200, 20],
                [255u8, 255, 80],
            ),
            (
                "soft_light",
                [128u8, 128, 128],
                [128u8, 128, 128],
                [128u8, 128, 128],
            ),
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

            let decoded =
                duckx_render::decode_image_bytes(&std::fs::read(&out_png).unwrap()).unwrap();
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
        let decoded =
            duckx_render::decode_image_bytes(&std::fs::read(&dissolve_png).unwrap()).unwrap();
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

        // Filled + stroked path keeps its fill and emits "<Name> Stroke" immediately above it.
        let filled_cmds = dir.join("filled_outline.json");
        std::fs::write(
            &filled_cmds,
            r#"[
                {
                    "cmd": "add_rect",
                    "name": "FilledCard",
                    "x": 0.0,
                    "y": 100.0,
                    "width": 100.0,
                    "height": 40.0,
                    "fill": { "r": 0.1, "g": 0.6, "b": 0.9, "a": 1.0 },
                    "stroke": { "r": 1.0, "g": 0.4, "b": 0.2, "a": 1.0 },
                    "stroke_width": 8.0,
                    "as": "card"
                },
                { "cmd": "outline_stroke", "keys": ["$card"] }
            ]"#,
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            filled_cmds.display().to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();
        let loaded2 = load_package_from_path(&doc_path).unwrap().document;
        let card_id = loaded2.objects_by_name("FilledCard")[0];
        let stroke_id = loaded2.objects_by_name("FilledCard Stroke")[0];
        let duckx_core::Payload::Path(card_path) = loaded2.object_payload(card_id).unwrap() else {
            panic!("expected fill path");
        };
        let duckx_core::Payload::Path(stroke_path) = loaded2.object_payload(stroke_id).unwrap()
        else {
            panic!("expected stroke path");
        };
        assert!(card_path.has_visible_fill());
        assert_eq!(card_path.stroke_width, 0.0);
        assert!(stroke_path.has_visible_fill());
        assert!(stroke_path.size().x > 100.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn color_and_color_ramp_schema_and_exec() {
        let dir = temp_dir("color-ramp-cli");
        let doc_path = dir.join("ramp.duckx");
        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

        let color_schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:color".into(),
            "--json".into(),
        ]);
        assert!(
            color_schema.is_ok(),
            "color schema failed: {color_schema:?}"
        );
        let ramp_schema = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:color_ramp".into(),
            "--json".into(),
        ]);
        assert!(
            ramp_schema.is_ok(),
            "color_ramp schema failed: {ramp_schema:?}"
        );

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
        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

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
            let res = run_args(&[
                "schema".into(),
                "--kind".into(),
                kind.into(),
                "--json".into(),
            ]);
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
        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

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
        for f in [
            "png", "jpeg", "tiff", "exr", "webp", "bmp", "tga", "qoi", "hdr", "pnm",
        ] {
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
        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--force".into(),
        ])
        .unwrap();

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

        let out_svg = dir.join("export.svg");
        let svg_json = run_args(&[
            "export".into(),
            format!("{}/Card", doc_path.display()),
            "--out".into(),
            out_svg.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let svg_val: serde_json::Value = serde_json::from_str(&svg_json).unwrap();
        assert_eq!(svg_val["ok"], true);
        let svg_text = std::fs::read_to_string(&out_svg).unwrap();
        assert!(svg_text.contains("<svg"), "{svg_text}");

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

        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--force".into(),
        ])
        .unwrap();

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
        assert!(
            serde_json::from_str::<Vec<serde_json::Value>>(&socks)
                .unwrap()
                .is_empty()
        );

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

    #[cfg(feature = "ocr")]
    #[test]
    fn cli_plugins_runtime_reports_plugin_requirements() {
        let dir = temp_dir("plugins_runtime_cli");
        let plugins_dir = dir.join("plugins");
        let cfg_path = dir.join("plugins_config.json");
        let sample_target = plugins_dir.join("built-in-plugins").join("sample_ai");
        std::fs::create_dir_all(&sample_target).unwrap();

        std::fs::write(
            sample_target.join("__init__.py"),
            r#"import duckx

duckx_info = {
    "id": "duckx.sample_ai",
    "name": "Sample AI",
    "version": (1, 0, 0),
    "author": "Test",
    "category": "AI",
    "description": "Synthetic runtime test add-on.",
}

def main(addon: duckx.Addon):
    pass
"#,
        )
        .unwrap();
        std::fs::write(
            sample_target.join("requirements.txt"),
            "torch>=2.1.0\ndiffusers>=0.28.0\nsafetensors>=0.4.0\n",
        )
        .unwrap();

        let out = run_args(&[
            "plugins".into(),
            "runtime".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(val["ok"], true);
        let pkgs = val["runtime"]["packages"].as_array().unwrap();
        assert!(pkgs.iter().any(|p| p["name"] == "torch"));
        assert!(pkgs.iter().any(|p| p["name"] == "diffusers"));
        assert!(pkgs.iter().any(|p| p["name"] == "safetensors"));
        let addons = val["runtime"]["addons"].as_array().unwrap();
        assert!(addons.iter().any(|a| a["plugin_id"] == "duckx.sample_ai"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "ocr")]
    #[test]
    fn cli_models_lists_and_filters_local_models() {
        let dir = temp_dir("models_cli");
        let ocr_dir = dir.join("ocr").join("ocrs");
        let ckpt_dir = dir.join("checkpoints");
        let diff_dir = dir.join("diffusion_models");
        let vae_dir = dir.join("vae");
        std::fs::create_dir_all(&ocr_dir).unwrap();
        std::fs::create_dir_all(&ckpt_dir).unwrap();
        std::fs::create_dir_all(&diff_dir).unwrap();
        std::fs::create_dir_all(&vae_dir).unwrap();
        std::fs::write(ocr_dir.join("text-detection.rten"), b"abc").unwrap();
        std::fs::write(ckpt_dir.join("sdxl.safetensors"), b"12345").unwrap();
        std::fs::write(diff_dir.join("lotus-depth-d-v1-1.safetensors"), b"lotus").unwrap();
        std::fs::write(vae_dir.join("vae-ft-mse.safetensors"), b"vae").unwrap();

        let all_json = run_args(&[
            "models".into(),
            "--root".into(),
            dir.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&all_json).unwrap();
        assert_eq!(parsed["ok"], true);
        assert!(parsed["count"].as_u64().unwrap() >= 4);

        let ckpt_json = run_args(&[
            "models".into(),
            "--root".into(),
            dir.display().to_string(),
            "--category".into(),
            "checkpoints".into(),
            "--json".into(),
        ])
        .unwrap();
        let ckpt_val: serde_json::Value = serde_json::from_str(&ckpt_json).unwrap();
        let models = ckpt_val["models"].as_array().unwrap();
        assert!(
            models
                .iter()
                .any(|m| m["id"] == "checkpoints/sdxl.safetensors")
        );

        let diff_json = run_args(&[
            "models".into(),
            "--root".into(),
            dir.display().to_string(),
            "--category".into(),
            "diffusion_models".into(),
            "--json".into(),
        ])
        .unwrap();
        let diff_val: serde_json::Value = serde_json::from_str(&diff_json).unwrap();
        assert!(
            diff_val["models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == "diffusion_models/lotus-depth-d-v1-1.safetensors")
        );

        let vae_json = run_args(&[
            "models".into(),
            "--root".into(),
            dir.display().to_string(),
            "--category".into(),
            "vae".into(),
            "--json".into(),
        ])
        .unwrap();
        let vae_val: serde_json::Value = serde_json::from_str(&vae_json).unwrap();
        assert!(
            vae_val["models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == "vae/vae-ft-mse.safetensors")
        );

        let err = run_args_structured(&["models".into(), "--category".into(), "bogus".into()])
            .unwrap_err();
        assert_eq!(err.exit_code(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "ocr")]
    #[test]
    fn cli_ocr_validates_engine_and_mode_flags() {
        let err = run_args_structured(&[
            "ocr".into(),
            "sample.png".into(),
            "--engine".into(),
            "unknown-engine".into(),
        ])
        .unwrap_err();
        assert_eq!(err.exit_code(), 2);

        let err = run_args_structured(&[
            "ocr".into(),
            "sample.png".into(),
            "--mode".into(),
            "invalid".into(),
        ])
        .unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn cli_custom_node_model_file_and_handle_sockets_round_trip() {
        let dir = temp_dir("custom_model_handle");
        let doc_path = dir.join("ai_graph.duckx");
        let cmds_path = dir.join("cmds.json");
        let bad_cmds_path = dir.join("bad_cmds.json");

        run_args(&[
            "init".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();

        let batch = serde_json::json!([
            {
                "cmd": "add_custom_node",
                "name": "CheckpointLoader",
                "custom": {
                    "type_id": "ai.checkpoint_loader",
                    "title": "Load Checkpoint",
                    "sockets": [
                        { "key": "model", "ty": "handle", "dir": "out", "handle_tag": "MODEL" },
                        { "key": "vae", "ty": "handle", "dir": "out", "handle_tag": "VAE" }
                    ],
                    "param_defs": [
                        {
                            "key": "ckpt",
                            "label": "Checkpoint",
                            "kind": {
                                "type": "model_file",
                                "category": "checkpoints",
                                "extensions": ["safetensors"],
                                "source_url": "https://huggingface.co/Comfy-Org/lotus",
                                "example_files": ["lotus-depth-d-v1-1.safetensors"],
                                "hint": "Place in models/checkpoints/"
                            },
                            "default": "sdxl_base.safetensors"
                        }
                    ],
                    "params": { "ckpt": "sdxl_base.safetensors" }
                },
                "x": 0.0,
                "y": 0.0,
                "as": "loader"
            },
            {
                "cmd": "add_custom_node",
                "name": "KSampler",
                "custom": {
                    "type_id": "ai.ksampler",
                    "title": "KSampler",
                    "sockets": [
                        { "key": "model", "ty": "handle", "dir": "in", "handle_tag": "MODEL" },
                        { "key": "latent", "ty": "handle", "dir": "out", "handle_tag": "LATENT" }
                    ],
                    "param_defs": [],
                    "params": {}
                },
                "x": 320.0,
                "y": 0.0,
                "as": "sampler"
            },
            {
                "cmd": "connect_by_keys",
                "from_key": "$loader",
                "from_socket": "model",
                "to_key": "$sampler",
                "to_socket": "model"
            }
        ]);
        std::fs::write(&cmds_path, serde_json::to_vec(&batch).unwrap()).unwrap();

        let out = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 3);

        // Inspect sockets --json exposes handle_tag.
        let sockets_json = run_args(&[
            "sockets".into(),
            doc_path.display().to_string(),
            "--name".into(),
            "CheckpointLoader".into(),
            "--json".into(),
        ])
        .unwrap();
        let sockets: serde_json::Value = serde_json::from_str(&sockets_json).unwrap();
        let arr = sockets.as_array().unwrap();
        assert_eq!(arr[0]["ty"], "handle");
        assert_eq!(arr[0]["handle_tag"], "MODEL");
        assert_eq!(arr[1]["handle_tag"], "VAE");

        // Inspect full JSON preserves ModelFile guide metadata.
        let full_json = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--full".into(),
            "--json".into(),
        ])
        .unwrap();
        let full: serde_json::Value = serde_json::from_str(&full_json).unwrap();
        let loader_kind = full["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == "CheckpointLoader")
            .unwrap()["data"]["params"]["param_defs"][0]["kind"]
            .clone();
        assert_eq!(
            loader_kind["source_url"],
            "https://huggingface.co/Comfy-Org/lotus"
        );
        assert_eq!(
            loader_kind["example_files"],
            serde_json::json!(["lotus-depth-d-v1-1.safetensors"])
        );
        assert_eq!(loader_kind["hint"], "Place in models/checkpoints/");

        // Mismatched Handle tags (VAE -> MODEL) must be rejected.
        let loaded = load_package_from_path(&doc_path).unwrap();
        let loader_id = loaded.document.objects_by_name("CheckpointLoader")[0];
        let sampler_id = loaded.document.objects_by_name("KSampler")[0];
        let loader_key = loaded.document.object(loader_id).unwrap().key().to_string();
        let sampler_key = loaded
            .document
            .object(sampler_id)
            .unwrap()
            .key()
            .to_string();

        let bad_connect = serde_json::json!([
            {
                "cmd": "connect_by_keys",
                "from_key": loader_key,
                "from_socket": "vae",
                "to_key": sampler_key,
                "to_socket": "model"
            }
        ]);
        std::fs::write(&bad_cmds_path, serde_json::to_vec(&bad_connect).unwrap()).unwrap();
        let err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            bad_cmds_path.display().to_string(),
        ])
        .unwrap_err();
        assert_eq!(err.exit_code(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn cli_plugins_install_list_check_run_disable_and_remove() {
        let dir = temp_dir("plugins_cli");
        let plugins_dir = dir.join("plugins");
        let cfg_path = dir.join("plugins_config.json");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&models_dir).unwrap();

        let src_py = dir.join("greet_addon.py");
        std::fs::write(
            &src_py,
            r#"
import duckx

duckx_info = {
    "id": "cli.greet_addon",
    "name": "CLI Greet Addon",
    "version": (1, 0, 0),
    "category": "AI",
}

class Greet(duckx.Node):
    id = "cli.greet"
    title = "Greet"
    outputs = [duckx.TextOut("greeting")]
    params = [duckx.String("who", default="Duckx")]

    def run(self, ctx, who="Duckx"):
        return {"greeting": f"Hello {who}!"}

def main(addon: duckx.Addon):
    addon.add(Greet)
"#,
        )
        .unwrap();

        // Install .py addon
        let inst_json = run_args(&[
            "plugins".into(),
            "install".into(),
            src_py.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let inst_val: serde_json::Value = serde_json::from_str(&inst_json).unwrap();
        assert_eq!(inst_val["ok"], true);
        assert_eq!(inst_val["installed"]["manifest"]["id"], "cli.greet_addon");

        // List addons
        let list_json = run_args(&[
            "plugins".into(),
            "list".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let list_val: serde_json::Value = serde_json::from_str(&list_json).unwrap();
        assert_eq!(list_val["count"], 1);

        // If Python 3.9+ is available on this machine, verify live check + run!
        if duckx_services::plugins::detect_python(None).is_ok() {
            let check_json = run_args(&[
                "plugins".into(),
                "check".into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
                "--models-dir".into(),
                models_dir.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let check_val: serde_json::Value = serde_json::from_str(&check_json).unwrap();
            assert_eq!(check_val["health"]["status"], "ok");
            assert_eq!(check_val["sync"]["nodes"].as_array().unwrap().len(), 1);

            let run_json = run_args(&[
                "plugins".into(),
                "run".into(),
                "cli.greet".into(),
                "--params".into(),
                r#"{"who":"Blender"}"#.into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
                "--models-dir".into(),
                models_dir.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let run_val: serde_json::Value = serde_json::from_str(&run_json).unwrap();
            assert_eq!(run_val["outputs"]["greeting"], "Hello Blender!");
        }

        // Disable + Remove
        run_args(&[
            "plugins".into(),
            "disable".into(),
            "cli.greet_addon".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();
        run_args(&[
            "plugins".into(),
            "remove".into(),
            "cli.greet_addon".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();

        let after_json = run_args(&[
            "plugins".into(),
            "list".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let after_val: serde_json::Value = serde_json::from_str(&after_json).unwrap();
        assert_eq!(after_val["count"], 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn cli_plugins_separates_builtin_and_external_and_protects_builtin_remove() {
        let dir = temp_dir("plugins_builtin_sep");
        let plugins_dir = dir.join("plugins");
        let cfg_path = dir.join("plugins_config.json");
        let local_builtin_src = dir.join("repo-built-in-plugins");
        std::fs::create_dir_all(local_builtin_src.join("sample_builtin")).unwrap();
        std::fs::write(
            local_builtin_src.join("sample_builtin").join("__init__.py"),
            "duckx_info = {'id': 'builtin.sample', 'name': 'Sample Builtin', 'version': (1, 0, 0)}\n",
        )
        .unwrap();

        let ext_py = dir.join("user_ext.py");
        std::fs::write(
            &ext_py,
            "duckx_info = {'id': 'user.ext', 'name': 'User Ext', 'version': '0.1.0'}\n",
        )
        .unwrap();

        let upd_json = run_args(&[
            "plugins".into(),
            "update-builtin".into(),
            "--from-local".into(),
            local_builtin_src.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let upd_val: serde_json::Value = serde_json::from_str(&upd_json).unwrap();
        assert_eq!(upd_val["ok"], true);
        assert_eq!(upd_val["report"]["added_ids"][0], "builtin.sample");

        run_args(&[
            "plugins".into(),
            "install".into(),
            ext_py.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();

        assert!(
            plugins_dir
                .join("external-plugins")
                .join("user.ext.py")
                .is_file()
        );
        assert!(
            plugins_dir
                .join("built-in-plugins")
                .join("sample_builtin")
                .join("__init__.py")
                .is_file()
        );

        let list_json = run_args(&[
            "plugins".into(),
            "list".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let list_val: serde_json::Value = serde_json::from_str(&list_json).unwrap();
        assert_eq!(list_val["count"], 2);
        let plugins = list_val["plugins"].as_array().unwrap();
        let b = plugins
            .iter()
            .find(|p| p["manifest"]["id"] == "builtin.sample")
            .unwrap();
        assert_eq!(b["origin"], "built_in");
        let e = plugins
            .iter()
            .find(|p| p["manifest"]["id"] == "user.ext")
            .unwrap();
        assert_eq!(e["origin"], "external");

        // Built-in plugin cannot be removed, only disabled/enabled.
        assert!(
            run_args(&[
                "plugins".into(),
                "remove".into(),
                "builtin.sample".into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
            ])
            .is_err()
        );
        run_args(&[
            "plugins".into(),
            "disable".into(),
            "builtin.sample".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();
        run_args(&[
            "plugins".into(),
            "enable".into(),
            "builtin.sample".into(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn cli_plugins_loads_and_runs_hello_plugin_example_without_plugin_json() {
        let dir = temp_dir("hello_plugin_example");
        let plugins_dir = dir.join("plugins");
        let cfg_path = dir.join("plugins_config.json");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&models_dir).unwrap();

        let example_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("built-in-plugins")
            .join("hello_plugin");

        let inst_json = run_args(&[
            "plugins".into(),
            "install".into(),
            example_dir.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let inst_val: serde_json::Value = serde_json::from_str(&inst_json).unwrap();
        assert_eq!(inst_val["ok"], true);
        assert_eq!(inst_val["installed"]["manifest"]["id"], "demo.hello_plugin");

        if duckx_services::plugins::detect_python(None).is_ok() {
            let check_json = run_args(&[
                "plugins".into(),
                "check".into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
                "--models-dir".into(),
                models_dir.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let check_val: serde_json::Value = serde_json::from_str(&check_json).unwrap();
            assert_eq!(check_val["sync"]["errors"], serde_json::json!({}));
            assert_eq!(check_val["sync"]["nodes"].as_array().unwrap().len(), 2);
            assert_eq!(check_val["sync"]["tools"].as_array().unwrap().len(), 2);
            assert_eq!(check_val["sync"]["objects"].as_array().unwrap().len(), 1);

            let run_json = run_args(&[
                "plugins".into(),
                "run".into(),
                "demo.hello.greet".into(),
                "--tool".into(),
                "--params".into(),
                r#"{"name":"Canvas"}"#.into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
                "--models-dir".into(),
                models_dir.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let run_val: serde_json::Value = serde_json::from_str(&run_json).unwrap();
            assert_eq!(run_val["outputs"]["message"], "Hello, Canvas!");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn cli_plugins_loads_pbrfusion4_builtin_schema_without_ml_runtime() {
        let dir = temp_dir("pbrfusion4_builtin");
        let plugins_dir = dir.join("plugins");
        let cfg_path = dir.join("plugins_config.json");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&models_dir).unwrap();

        let example_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("built-in-plugins")
            .join("pbrfusion4");

        let inst_json = run_args(&[
            "plugins".into(),
            "install".into(),
            example_dir.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let inst_val: serde_json::Value = serde_json::from_str(&inst_json).unwrap();
        assert_eq!(inst_val["ok"], true);
        assert_eq!(inst_val["installed"]["manifest"]["id"], "duckx.pbrfusion4");

        if duckx_services::plugins::detect_python(None).is_ok() {
            let check_json = run_args(&[
                "plugins".into(),
                "check".into(),
                "--dir".into(),
                plugins_dir.display().to_string(),
                "--config".into(),
                cfg_path.display().to_string(),
                "--models-dir".into(),
                models_dir.display().to_string(),
                "--json".into(),
            ])
            .unwrap();
            let check_val: serde_json::Value = serde_json::from_str(&check_json).unwrap();
            assert_eq!(check_val["sync"]["errors"], serde_json::json!({}));
            let nodes = check_val["sync"]["nodes"].as_array().unwrap();
            let type_ids: Vec<&str> = nodes.iter().filter_map(|n| n["type_id"].as_str()).collect();
            assert!(type_ids.contains(&"duckx.pbrfusion4.maps"));
            assert!(type_ids.contains(&"duckx.pbrfusion4.load_model"));
            let maps = nodes
                .iter()
                .find(|n| n["type_id"] == "duckx.pbrfusion4.maps")
                .unwrap();
            let weight_def = maps["param_defs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["key"] == "weights")
                .unwrap();
            assert_eq!(weight_def["kind"]["type"], "model_file");
            assert_eq!(weight_def["kind"]["category"], "custom");
            assert_eq!(
                weight_def["kind"]["source_url"],
                "https://huggingface.co/NightRaven109/PBRFusion4"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(all(feature = "render", feature = "plugins"))]
    #[test]
    fn cli_render_node_runs_hybrid_python_addon_and_rust_pipeline() {
        if duckx_services::plugins::detect_python(None).is_err() {
            return;
        }
        let dir = temp_dir("hybrid_ai_rust");
        let plugins_dir = dir.join("plugins");
        let models_dir = dir.join("models");
        let ckpt_dir = models_dir.join("checkpoints");
        let cfg_path = dir.join("plugins_config.json");
        std::fs::create_dir_all(&ckpt_dir).unwrap();
        // Store RGB color inside a mock checkpoint file!
        std::fs::write(ckpt_dir.join("warm.safetensors"), b"20,40,60").unwrap();

        // Single-file Blender-style Python Add-on using pure stdlib PNG writer (zero Pillow needed!).
        let addon_py = dir.join("swatch_addon.py");
        std::fs::write(
            &addon_py,
            r#"
import struct, zlib
import duckx

duckx_info = {
    "id": "demo.swatch_ai",
    "name": "Demo Swatch AI",
    "version": (1, 0, 0),
    "category": "AI",
}

def _write_solid_png(path, w, h, r, g, b):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + bytes([r, g, b, 255]) * w for _ in range(h))
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")
    path.write_bytes(png)

class LoadPalette(duckx.Node):
    id = "demo.load_palette"
    title = "Load Palette"
    params = [duckx.ModelFile("ckpt", category="checkpoints", extensions=["safetensors"])]
    outputs = [duckx.HandleOut("model", tag="MODEL")]

    def run(self, ctx: duckx.Context, ckpt: str):
        p = ctx.resolve_model("checkpoints", ckpt)
        rgb = [int(x) for x in p.read_text(encoding="utf-8").strip().split(",")]
        weights = ctx.load_cached(f"pal:{ckpt}", lambda: {"rgb": rgb})
        return {"model": ctx.put_handle("MODEL", weights)}

class RenderSwatch(duckx.Node):
    id = "demo.render_swatch"
    title = "Render Swatch"
    inputs = [duckx.HandleIn("model", tag="MODEL")]
    outputs = [duckx.ImageOut("image")]

    def run(self, ctx: duckx.Context, model: str):
        w = ctx.get_handle(model, expected_tag="MODEL")
        r, g, b = w["rgb"]
        out_path = ctx.temp_file(".png")
        _write_solid_png(out_path, 4, 4, r, g, b)
        return {"image": str(out_path)}

def main(addon: duckx.Addon):
    addon.add(LoadPalette, RenderSwatch)
"#,
        )
        .unwrap();

        run_args(&[
            "plugins".into(),
            "install".into(),
            addon_py.display().to_string(),
            "--dir".into(),
            plugins_dir.display().to_string(),
            "--config".into(),
            cfg_path.display().to_string(),
        ])
        .unwrap();

        let doc_path = dir.join("hybrid.duckx");
        let cmds_path = dir.join("cmds.json");
        let out_png = dir.join("final.png");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();

        // Pipeline: Python LoadPalette -MODEL-> Python RenderSwatch -IMAGE-> Rust Invert(100%) -> ImageOutput!
        let batch = serde_json::json!([
            {
                "cmd": "add_custom_node",
                "name": "LoadPalette",
                "custom": {
                    "type_id": "demo.load_palette",
                    "title": "Load Palette",
                    "sockets": [
                        { "key": "model", "ty": "handle", "dir": "out", "handle_tag": "MODEL" }
                    ],
                    "param_defs": [
                        {
                            "key": "ckpt",
                            "label": "Checkpoint",
                            "kind": { "type": "model_file", "category": "checkpoints", "extensions": ["safetensors"] },
                            "default": "warm.safetensors"
                        }
                    ],
                    "params": { "ckpt": "warm.safetensors" }
                },
                "as": "loader"
            },
            {
                "cmd": "add_custom_node",
                "name": "RenderSwatch",
                "custom": {
                    "type_id": "demo.render_swatch",
                    "title": "Render Swatch",
                    "sockets": [
                        { "key": "model", "ty": "handle", "dir": "in", "handle_tag": "MODEL" },
                        { "key": "image", "ty": "image", "dir": "out" }
                    ],
                    "param_defs": [],
                    "params": {}
                },
                "as": "gen"
            },
            {
                "cmd": "add_node",
                "name": "Invert",
                "kind": "invert",
                "params": { "amount": 100.0 },
                "as": "inv"
            },
            {
                "cmd": "add_node",
                "name": "FinalOut",
                "kind": "image_output",
                "as": "sink"
            },
            { "cmd": "connect_by_keys", "from_key": "$loader", "from_socket": "model", "to_key": "$gen", "to_socket": "model" },
            { "cmd": "connect_by_keys", "from_key": "$gen", "from_socket": "image", "to_key": "$inv", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$inv", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
        ]);
        std::fs::write(&cmds_path, serde_json::to_vec(&batch).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
        ])
        .unwrap();

        run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "FinalOut".into(),
            "--plugins-dir".into(),
            plugins_dir.display().to_string(),
            "--models-dir".into(),
            models_dir.display().to_string(),
            "--out".into(),
            out_png.display().to_string(),
        ])
        .unwrap();

        let png_bytes = std::fs::read(&out_png).unwrap();
        let decoded = duckx_render::decode_image_bytes(&png_bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (4, 4));
        // Python produced RGB (20, 40, 60) -> Rust Invert(100%) produces (235, 215, 195)!
        assert_eq!(&decoded.rgba[..4], &[235, 215, 195, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_presets_save_list_apply_and_remove_work_without_render() {
        let dir = temp_dir("presets_e2e");
        let presets_dir = dir.join("presets");
        let src_doc = dir.join("src.duckx");
        let dst_doc = dir.join("dst.duckx");
        let cmds_path = dir.join("cmds.json");

        run_args(&["init".into(), src_doc.display().to_string()]).unwrap();
        let batch = serde_json::json!([
            { "cmd": "add_node", "name": "Inv", "kind": "invert", "params": { "amount": 80.0 }, "as": "inv" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "out" },
            { "cmd": "connect_by_keys", "from_key": "$inv", "from_socket": "image", "to_key": "$out", "to_socket": "image" }
        ]);
        std::fs::write(&cmds_path, serde_json::to_vec(&batch).unwrap()).unwrap();
        run_args(&[
            "exec".into(),
            src_doc.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
        ])
        .unwrap();

        let saved_json = run_args(&[
            "presets".into(),
            "save".into(),
            src_doc.display().to_string(),
            "--name".into(),
            "Quick Invert".into(),
            "--tool".into(),
            "upscale".into(),
            "--presets-dir".into(),
            presets_dir.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let saved: serde_json::Value = serde_json::from_str(&saved_json).unwrap();
        assert_eq!(saved["preset"]["id"], "quick-invert");
        assert_eq!(saved["preset"]["node_count"], 2);

        let list_json = run_args(&[
            "presets".into(),
            "list".into(),
            "--presets-dir".into(),
            presets_dir.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let listed: serde_json::Value = serde_json::from_str(&list_json).unwrap();
        assert_eq!(listed["count"], 1);

        let applied_json = run_args(&[
            "presets".into(),
            "apply".into(),
            "quick-invert".into(),
            dst_doc.display().to_string(),
            "--create".into(),
            "--x".into(),
            "120".into(),
            "--y".into(),
            "80".into(),
            "--presets-dir".into(),
            presets_dir.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let applied: serde_json::Value = serde_json::from_str(&applied_json).unwrap();
        assert_eq!(applied["imported_count"], 2);

        let insp_json = run_args(&[
            "inspect".into(),
            dst_doc.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let insp: serde_json::Value = serde_json::from_str(&insp_json).unwrap();
        assert_eq!(insp["nodes"], 2);
        assert_eq!(insp["connections"], 1);

        run_args(&[
            "presets".into(),
            "remove".into(),
            "quick-invert".into(),
            "--presets-dir".into(),
            presets_dir.display().to_string(),
        ])
        .unwrap();
        let after_json = run_args(&[
            "presets".into(),
            "list".into(),
            "--presets-dir".into(),
            presets_dir.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let after: serde_json::Value = serde_json::from_str(&after_json).unwrap();
        assert_eq!(after["count"], 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_photo_nodes_schema_sockets_and_lut_fs_policy() {
        let dir = temp_dir("photo_nodes_schema");
        let doc_path = dir.join("photo.duckx");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();

        // Schema & sockets expose the new photo editing nodes.
        let schema_json = run_args(&[
            "schema".into(),
            "--kind".into(),
            "node:light".into(),
            "--json".into(),
        ])
        .unwrap();
        let schema: serde_json::Value = serde_json::from_str(&schema_json).unwrap();
        assert_eq!(schema["kind"], "node");
        assert_eq!(schema["default_data"]["kind"], "light");

        let sockets_json = run_args(&[
            "sockets".into(),
            "--kind".into(),
            "light".into(),
            "--json".into(),
        ])
        .unwrap();
        let sockets: serde_json::Value = serde_json::from_str(&sockets_json).unwrap();
        let arr = sockets.as_array().expect("sockets array");
        assert!(
            arr.iter()
                .any(|s| s["key"] == "strength" && s["mask"] == true)
        );

        // FsPolicy blocks lut_3d path when --no-fs is enabled.
        let bad_cmds = dir.join("bad_lut.json");
        std::fs::write(
            &bad_cmds,
            serde_json::json!([
                { "cmd": "add_node", "name": "Lut", "kind": "lut_3d", "params": { "path": "C:/outside/film.cube" } }
            ])
            .to_string(),
        )
        .unwrap();
        let err = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            bad_cmds.display().to_string(),
            "--no-fs".into(),
        ])
        .unwrap_err();
        assert!(
            err.to_lowercase().contains("fs")
                || err.to_lowercase().contains("disabled")
                || err.to_lowercase().contains("path"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_render_node_chains_photo_pipeline_and_extended_filters() {
        let dir = temp_dir("photo_nodes_render");
        let doc_path = dir.join("photo_graph.duckx");
        let cmds_path = dir.join("photo_cmds.json");
        let out_png = dir.join("photo_out.png");
        let lut_path = dir.join("identity.cube");

        let mut lut_txt = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    lut_txt.push_str(&format!("{r}.0 {g}.0 {b}.0\n"));
                }
            }
        }
        std::fs::write(&lut_path, lut_txt).unwrap();

        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();
        let batch = serde_json::json!([
            { "cmd": "add_node", "name": "Src", "kind": "color", "params": { "r": 0.4, "g": 0.5, "b": 0.6, "a": 1.0 }, "as": "src" },
            { "cmd": "add_node", "name": "Mask", "kind": "photo_mask", "params": { "mode": "linear_gradient" }, "as": "mask" },
            { "cmd": "add_node", "name": "Light", "kind": "light", "params": { "exposure": 0.5, "highlights": -15.0, "shadows": 20.0 }, "as": "light" },
            { "cmd": "add_node", "name": "WB", "kind": "white_balance", "params": { "temperature": 15.0, "vibrance": 20.0 }, "as": "wb" },
            { "cmd": "add_node", "name": "Curve", "kind": "tone_curve", "params": { "master": [[0.0, 0.0], [0.5, 0.55], [1.0, 1.0]] }, "as": "curve" },
            { "cmd": "add_node", "name": "Mixer", "kind": "color_mixer", "as": "mixer" },
            { "cmd": "add_node", "name": "Grade", "kind": "color_grading", "as": "grade" },
            { "cmd": "add_node", "name": "Lut", "kind": "lut_3d", "params": { "path": lut_path.display().to_string(), "intensity": 100.0 }, "as": "lut" },
            { "cmd": "add_node", "name": "Presence", "kind": "presence", "params": { "clarity": 10.0 }, "as": "presence" },
            { "cmd": "add_node", "name": "Sharpen", "kind": "sharpen", "params": { "amount": 30.0 }, "as": "sharpen" },
            { "cmd": "add_node", "name": "Denoise", "kind": "denoise", "params": { "luminance": 15.0 }, "as": "denoise" },
            { "cmd": "add_node", "name": "HP", "kind": "filters", "params": { "filter": "high_pass", "radius": 2.0 }, "as": "hp" },
            { "cmd": "add_node", "name": "Off", "kind": "offset", "params": { "offset_x": 8.0, "offset_y": 4.0, "wrap_mode": "wrap_around" }, "as": "off" },
            { "cmd": "add_node", "name": "Scopes", "kind": "scopes", "params": { "mode": "histogram" }, "as": "scopes" },
            { "cmd": "add_node", "name": "Out", "kind": "image_output", "as": "sink" },
            { "cmd": "connect_by_keys", "from_key": "$src", "from_socket": "image", "to_key": "$light", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$mask", "from_socket": "image", "to_key": "$light", "to_socket": "strength" },
            { "cmd": "connect_by_keys", "from_key": "$light", "from_socket": "image", "to_key": "$wb", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$wb", "from_socket": "image", "to_key": "$curve", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$curve", "from_socket": "image", "to_key": "$mixer", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$mixer", "from_socket": "image", "to_key": "$grade", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$grade", "from_socket": "image", "to_key": "$lut", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$lut", "from_socket": "image", "to_key": "$presence", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$presence", "from_socket": "image", "to_key": "$sharpen", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$sharpen", "from_socket": "image", "to_key": "$denoise", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$denoise", "from_socket": "image", "to_key": "$hp", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$hp", "from_socket": "image", "to_key": "$off", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$off", "from_socket": "image", "to_key": "$scopes", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$scopes", "from_socket": "image", "to_key": "$sink", "to_socket": "image" }
        ]);
        std::fs::write(&cmds_path, batch.to_string()).unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--allow-dir".into(),
            dir.display().to_string(),
            "--atomic".into(),
        ])
        .unwrap();

        let rendered_json = run_args(&[
            "render-node".into(),
            doc_path.display().to_string(),
            "--sink".into(),
            "Out".into(),
            "--out".into(),
            out_png.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let meta: serde_json::Value = serde_json::from_str(&rendered_json).unwrap();
        assert!(out_png.exists());
        assert!(meta["width"].as_u64().unwrap() > 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_inspect_text_shows_flows_and_sockets_flag_controls_json() {
        let dir = temp_dir("inspect_flows_sockets");
        let doc_path = dir.join("board.duckx");
        let cmds_path = dir.join("cmds.json");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();

        let batch = serde_json::json!([
            { "cmd": "add_frame", "name": "Card", "x": 0.0, "y": 0.0, "width": 220.0, "height": 100.0, "as": "card" },
            { "cmd": "add_rect", "name": "A", "parent_key": "$card", "x": 10.0, "y": 30.0, "width": 40.0, "height": 40.0, "fill": { "r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0 }, "as": "a" },
            { "cmd": "add_rect", "name": "B", "parent_key": "$card", "x": 160.0, "y": 30.0, "width": 40.0, "height": 40.0, "fill": { "r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0 }, "as": "b" },
            { "cmd": "add_flow", "from": { "key": "$a", "anchor": "e" }, "to": { "key": "$b", "anchor": "w" }, "label": "link", "style": { "stroke": { "r": 1.0, "g": 0.1, "b": 0.1, "a": 1.0 }, "stroke_width": 6.0 } },
            { "cmd": "add_node", "name": "Val", "kind": "value", "x": 400.0, "y": 0.0 }
        ]);
        std::fs::write(&cmds_path, batch.to_string()).unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
        ])
        .unwrap();

        let card_ref = format!("{}/Card", doc_path.display());

        // Text inspect includes flows summary.
        let text = run_args(&["inspect".into(), card_ref.clone()]).unwrap();
        assert!(text.contains("flows: 1"), "expected flows line in:\n{text}");
        assert!(text.contains("\"link\""), "expected flow label in:\n{text}");

        // Default JSON omits sockets on unwired non-node objects, but keeps them on nodes.
        let compact_json = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let compact: serde_json::Value = serde_json::from_str(&compact_json).unwrap();
        let items = compact["items"].as_array().unwrap();
        let find_item = |name: &str| {
            items
                .iter()
                .find(|v| v["name"].as_str() == Some(name))
                .unwrap()
        };
        assert!(find_item("Card").get("sockets").is_none());
        assert!(find_item("A").get("sockets").is_none());
        assert!(find_item("Val").get("sockets").is_some());

        // --sockets brings sockets back on objects that define sockets (Frames have none).
        let with_sockets_json = run_args(&[
            "inspect".into(),
            card_ref.clone(),
            "--sockets".into(),
            "--json".into(),
        ])
        .unwrap();
        let with_sockets: serde_json::Value = serde_json::from_str(&with_sockets_json).unwrap();
        let ws_items = with_sockets["items"].as_array().unwrap();
        assert!(
            ws_items
                .iter()
                .filter(|v| v["kind"].as_str() != Some("container"))
                .all(|v| v.get("sockets").is_some())
        );

        // `get` honors default omission and --sockets.
        let get_default_json = run_args(&[
            "get".into(),
            card_ref.clone(),
            "--tree".into(),
            "--json".into(),
        ])
        .unwrap();
        let get_default: Vec<serde_json::Value> = serde_json::from_str(&get_default_json).unwrap();
        assert!(get_default.iter().all(|v| v.get("sockets").is_none()));

        let get_sock_json = run_args(&[
            "get".into(),
            card_ref.clone(),
            "--tree".into(),
            "--sockets".into(),
            "--json".into(),
        ])
        .unwrap();
        let get_sock: Vec<serde_json::Value> = serde_json::from_str(&get_sock_json).unwrap();
        assert!(
            get_sock
                .iter()
                .filter(|v| v["kind"].as_str() != Some("container"))
                .all(|v| v.get("sockets").is_some())
        );

        #[cfg(feature = "render")]
        {
            let out_png = dir.join("card.png");
            run_args(&[
                "export".into(),
                card_ref,
                "--scale".into(),
                "1".into(),
                "--padding".into(),
                "8".into(),
                "--bg".into(),
                "#ffffff".into(),
                "--out".into(),
                out_png.display().to_string(),
            ])
            .unwrap();
            let bytes = std::fs::read(&out_png).unwrap();
            let decoded = duckx_render::decode_image_bytes(&bytes).unwrap();
            let has_red_flow = decoded
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80);
            assert!(
                has_red_flow,
                "exported Card should include internal red flow"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(test)]
    pub(crate) fn write_test_recovery_duckx(path: &Path) {
        fn crc32_ieee(data: &[u8]) -> u32 {
            let mut crc: u32 = 0xffff_ffff;
            for &b in data {
                crc ^= b as u32;
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            !crc
        }
        let name = b"manifest.json";
        let data = br#"{"format":"duckx","version":3,"counts":{"objects":1,"nodes":0,"wires":0,"assets":0,"cache":0}}"#;
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let mut zip = Vec::new();
        // Local file header
        zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(data);
        // Central directory header
        let cd_offset = zip.len() as u32;
        zip.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(&size.to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(name);
        let cd_size = (zip.len() as u32) - cd_offset;
        // End of central directory
        zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, zip).unwrap();
    }

    #[test]
    fn cli_exec_refuses_to_overwrite_recovery_package_without_allow_recovery() {
        let dir =
            std::env::temp_dir().join(format!("duckx-cli-recovery-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let doc_path = dir.join("damaged.duckx");
        let cmds_path = dir.join("cmds.json");
        std::fs::write(
            &cmds_path,
            serde_json::json!([
                { "cmd": "add_rect", "name": "R", "x": 0.0, "y": 0.0, "width": 80.0, "height": 40.0 }
            ])
            .to_string(),
        )
        .unwrap();

        write_test_recovery_duckx(&doc_path);
        let original_bytes = std::fs::read(&doc_path).unwrap();

        let err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
        ])
        .expect_err("exec must refuse to overwrite recovery package");
        assert_eq!(err.code, "recovery");
        assert_eq!(err.exit_code(), 5);
        assert_eq!(
            std::fs::read(&doc_path).unwrap(),
            original_bytes,
            "refused exec must leave file untouched"
        );

        let ok = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--allow-recovery".into(),
        ]);
        assert!(
            ok.is_ok(),
            "exec with --allow-recovery should succeed: {ok:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(test)]
    pub(crate) fn write_test_duckx_with_app_version(path: &Path, app_version: &str) {
        fn crc32_ieee(data: &[u8]) -> u32 {
            let mut crc: u32 = 0xffff_ffff;
            for &b in data {
                crc ^= b as u32;
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            !crc
        }
        let manifest = format!(
            r#"{{"format":"duckx","version":3,"app_name":"duckx-canvas","app_version":"{app_version}","saved_at":"2026-12-27T00:00:00Z","counts":{{"objects":0,"nodes":0,"wires":0,"assets":0,"cache":0}}}}"#
        );
        let entries: Vec<(&[u8], &[u8])> = vec![
            (b"manifest.json", manifest.as_bytes()),
            (b"canvas.json", br#"{"order":[],"selection":[]}"#),
            (b"graph/nodes.json", b"[]"),
            (b"graph/wires.json", b"[]"),
        ];
        let mut zip = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in &entries {
            let offset = zip.len() as u32;
            let crc = crc32_ieee(data);
            let size = data.len() as u32;
            zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            zip.extend_from_slice(&20u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(&crc.to_le_bytes());
            zip.extend_from_slice(&size.to_le_bytes());
            zip.extend_from_slice(&size.to_le_bytes());
            zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(name);
            zip.extend_from_slice(data);

            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name);
        }
        let cd_offset = zip.len() as u32;
        let cd_size = cd.len() as u32;
        zip.extend_from_slice(&cd);
        zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, zip).unwrap();
    }

    #[test]
    fn cli_exec_refuses_newer_app_version_and_allows_override() {
        let dir =
            std::env::temp_dir().join(format!("duckx-cli-version-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let doc_path = dir.join("future.duckx");
        let cmds_path = dir.join("cmds.json");
        write_test_duckx_with_app_version(&doc_path, "99.0.0");
        let original_bytes = std::fs::read(&doc_path).unwrap();
        std::fs::write(
            &cmds_path,
            serde_json::json!([
                { "cmd": "add_rect", "name": "R", "x": 0.0, "y": 0.0, "width": 80.0, "height": 40.0 }
            ])
            .to_string(),
        )
        .unwrap();

        let err = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
        ])
        .expect_err("exec must refuse newer app_version");
        assert_eq!(err.code, "recovery");
        assert_eq!(err.exit_code(), 5);
        assert!(err.message.contains("99.0.0"), "{}", err.message);
        assert_eq!(std::fs::read(&doc_path).unwrap(), original_bytes);

        let ok = run_args_structured(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
            "--allow-recovery".into(),
        ]);
        assert!(ok.is_ok(), "{ok:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_backup_creates_copy_and_rotates_to_max_keep() {
        let dir = std::env::temp_dir().join(format!("duckx-cli-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backup_dir = dir.join("cli-backups");
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("board.duckx");
        std::fs::write(&doc_path, b"original-bytes-123").unwrap();

        let mut last = None;
        for _ in 0..5 {
            last = backup_existing_file_in_dir(&doc_path, &backup_dir, 3).unwrap();
        }
        let backup_path = last.expect("backup path");
        assert_eq!(std::fs::read(&backup_path).unwrap(), b"original-bytes-123");
        let count = std::fs::read_dir(&backup_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("duckx"))
            .count();
        assert_eq!(count, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_version_flag_prints_crate_version() {
        let out = run_args(&["--version".into()]).unwrap();
        assert_eq!(out, format!("duckx-cli {}", env!("CARGO_PKG_VERSION")));
        let out_short = run_args(&["-V".into()]).unwrap();
        assert_eq!(
            out_short,
            format!("duckx-cli {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn cli_exec_usage_mentions_live_agent() {
        let text = usage();
        assert!(text.contains("--agent <name>"), "{text}");
        assert!(text.contains("--color <hex|name>"), "{text}");
    }

    #[test]
    fn cli_inspect_text_and_exec_text_show_delta_and_auto_critique() {
        let dir = std::env::temp_dir().join(format!("duckx-cli-observe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("obs.duckx");
        let clean_cmds = dir.join("clean.json");
        let overlap_cmds = dir.join("overlap.json");

        std::fs::write(
            &clean_cmds,
            serde_json::to_vec(&serde_json::json!([
                { "cmd": "add_frame", "name": "Card", "x": 0.0, "y": 0.0, "width": 300.0, "height": 200.0, "as": "card" },
                { "cmd": "add_text", "name": "Title", "text": "Clean Header", "x": 20.0, "y": 24.0, "width": 200.0, "parent_key": "$card" }
            ]))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &overlap_cmds,
            serde_json::to_vec(&serde_json::json!([
                { "cmd": "add_rect", "name": "A", "x": 500.0, "y": 0.0, "width": 80.0, "height": 80.0 },
                { "cmd": "add_rect", "name": "B", "x": 520.0, "y": 10.0, "width": 80.0, "height": 80.0 }
            ]))
            .unwrap(),
        )
        .unwrap();

        let clean_out = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--commands".into(),
            clean_cmds.display().to_string(),
            "--text".into(),
        ])
        .unwrap();
        assert!(clean_out.contains("(+2 ~0 -0)"), "{clean_out}");
        assert!(clean_out.contains("\"Clean Header\""), "{clean_out}");
        assert!(!clean_out.contains("lint["), "{clean_out}");

        let overlap_out = run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            overlap_cmds.display().to_string(),
            "--text".into(),
        ])
        .unwrap();
        assert!(overlap_out.contains("(+2 ~0 -0)"), "{overlap_out}");
        assert!(
            overlap_out.contains("lint[warning|SIBLING_OVERLAP]"),
            "{overlap_out}"
        );

        let inspect_out = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--text".into(),
        ])
        .unwrap();
        assert!(inspect_out.contains("canvas: 4 objects"), "{inspect_out}");
        assert!(inspect_out.contains("\"Card\""), "{inspect_out}");

        let spatial_txt = run_args(&["spatial".into(), doc_path.display().to_string()]).unwrap();
        assert!(spatial_txt.contains("spatial: 4 objects"), "{spatial_txt}");
        assert!(spatial_txt.contains("OVERLAPS"), "{spatial_txt}");
        assert!(spatial_txt.contains("INSIDE"), "{spatial_txt}");

        let spatial_json = run_args(&[
            "spatial".into(),
            doc_path.display().to_string(),
            "--json".into(),
        ])
        .unwrap();
        let sp_val: serde_json::Value = serde_json::from_str(&spatial_json).unwrap();
        assert_eq!(sp_val["objects"], 4);
        assert_eq!(sp_val["occlusions"].as_array().unwrap().len(), 1);

        let map_txt = run_args(&[
            "map".into(),
            doc_path.display().to_string(),
            "--width".into(),
            "48".into(),
            "--height".into(),
            "16".into(),
        ])
        .unwrap();
        assert!(map_txt.contains("grid 48x16"), "{map_txt}");
        assert!(map_txt.contains("legend:"), "{map_txt}");
        assert!(map_txt.contains("overlaps:"), "{map_txt}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_exec_and_patch_gradient_paths_round_trip() {
        let dir = std::env::temp_dir().join(format!("duckx-cli-gradients-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("grad.duckx");
        let cmds_path = dir.join("cmds.json");

        std::fs::write(
            &cmds_path,
            serde_json::to_vec(&serde_json::json!([
                {
                    "cmd": "add_rect",
                    "name": "LinearRect",
                    "x": 0.0,
                    "y": 0.0,
                    "width": 120.0,
                    "height": 80.0,
                    "fill": {
                        "kind": "linear",
                        "start": [0.0, 0.5],
                        "end": [1.0, 0.5],
                        "spread": "reflect",
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ]
                    }
                },
                {
                    "cmd": "add_ellipse",
                    "name": "RadialEllipse",
                    "x": 160.0,
                    "y": 0.0,
                    "width": 100.0,
                    "height": 100.0,
                    "fill": {
                        "kind": "radial",
                        "center": [0.5, 0.5],
                        "radius": 0.5,
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.5, "b": 1.0, "a": 1.0 } }
                        ]
                    },
                    "stroke": {
                        "kind": "linear",
                        "start": [0.0, 0.0],
                        "end": [1.0, 1.0],
                        "stops": [
                            { "offset": 0.0, "color": { "r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 1.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ]
                    },
                    "stroke_width": 4.0
                },
                {
                    "cmd": "add_polygon",
                    "name": "Poly",
                    "sides": 5,
                    "x": 300.0,
                    "y": 0.0,
                    "width": 80.0,
                    "height": 80.0,
                    "fill": { "r": 0.2, "g": 0.3, "b": 0.4, "a": 1.0 },
                    "as": "poly"
                },
                {
                    "cmd": "patch_object",
                    "key": "$poly",
                    "patch": {
                        "fill": {
                            "kind": "linear",
                            "start": [0.0, 0.0],
                            "end": [1.0, 0.0],
                            "stops": [
                                { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                                { "offset": 1.0, "color": { "r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0 } }
                            ]
                        }
                    }
                },
                {
                    "cmd": "patch_object",
                    "key": "$poly",
                    "patch": {
                        "fill": {
                            "kind": "radial",
                            "center": [0.5, 0.5],
                            "radius": 0.5,
                            "stops": [
                                { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 } },
                                { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
                            ]
                        }
                    }
                },
                {
                    "cmd": "patch_object",
                    "key": "$poly",
                    "patch": {
                        "fill": { "r": 0.5, "g": 0.5, "b": 0.5, "a": 1.0 }
                    }
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
        ])
        .unwrap();

        let inspect_json = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--full".into(),
            "--json".into(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&inspect_json).unwrap();
        let items = val["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);

        let rect = items.iter().find(|i| i["name"] == "LinearRect").unwrap();
        assert_eq!(rect["data"]["fill"]["kind"], "linear");
        assert_eq!(rect["data"]["fill"]["spread"], "reflect");
        assert_eq!(rect["data"]["fill"]["stops"].as_array().unwrap().len(), 2);

        let ellipse = items.iter().find(|i| i["name"] == "RadialEllipse").unwrap();
        assert_eq!(ellipse["data"]["fill"]["kind"], "radial");
        assert_eq!(ellipse["data"]["stroke"]["kind"], "linear");

        let poly = items.iter().find(|i| i["name"] == "Poly").unwrap();
        assert_eq!(poly["data"]["fill"]["r"], 0.5);

        let schema_json = run_args(&[
            "schema".into(),
            "--kind".into(),
            "path".into(),
            "--json".into(),
        ])
        .unwrap();
        let schema_val: serde_json::Value = serde_json::from_str(&schema_json).unwrap();
        assert!(schema_val["paint_formats"]["solid"].is_object());
        assert_eq!(schema_val["paint_formats"]["linear"]["kind"], "linear");
        assert_eq!(schema_val["paint_formats"]["radial"]["kind"], "radial");
        assert_eq!(schema_val["paint_formats"]["conic"]["kind"], "conic");
        assert_eq!(schema_val["paint_formats"]["diamond"]["kind"], "diamond");
        assert_eq!(schema_val["paint_formats"]["freeform"]["kind"], "freeform");

        // Conic, Diamond, and Freeform exec + inspect round-trip.
        let proc_cmds = dir.join("proc_cmds.json");
        std::fs::write(
            &proc_cmds,
            serde_json::to_vec(&serde_json::json!([
                {
                    "cmd": "add_rect",
                    "name": "ConicBox",
                    "x": 0.0,
                    "y": 120.0,
                    "width": 80.0,
                    "height": 80.0,
                    "fill": {
                        "kind": "conic",
                        "center": [0.5, 0.5],
                        "angle": 30.0,
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ]
                    }
                },
                {
                    "cmd": "add_rect",
                    "name": "DiamondBox",
                    "x": 100.0,
                    "y": 120.0,
                    "width": 80.0,
                    "height": 80.0,
                    "fill": {
                        "kind": "diamond",
                        "center": [0.5, 0.5],
                        "radius": 0.5,
                        "angle": 15.0,
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
                        ]
                    }
                },
                {
                    "cmd": "add_rect",
                    "name": "FreeformBox",
                    "x": 200.0,
                    "y": 120.0,
                    "width": 80.0,
                    "height": 80.0,
                    "fill": {
                        "kind": "freeform",
                        "points": [
                            { "pos": [0.2, 0.2], "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "spread": 1.2 },
                            { "pos": [0.8, 0.8], "color": { "r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0 } }
                        ]
                    }
                }
            ]))
            .unwrap(),
        )
        .unwrap();
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            proc_cmds.display().to_string(),
            "--atomic".into(),
        ])
        .unwrap();
        let inspect2 = run_args(&[
            "inspect".into(),
            doc_path.display().to_string(),
            "--full".into(),
            "--json".into(),
        ])
        .unwrap();
        let val2: serde_json::Value = serde_json::from_str(&inspect2).unwrap();
        let items2 = val2["items"].as_array().unwrap();
        assert_eq!(
            items2.iter().find(|i| i["name"] == "ConicBox").unwrap()["data"]["fill"]["kind"],
            "conic"
        );
        assert_eq!(
            items2.iter().find(|i| i["name"] == "DiamondBox").unwrap()["data"]["fill"]["kind"],
            "diamond"
        );
        assert_eq!(
            items2.iter().find(|i| i["name"] == "FreeformBox").unwrap()["data"]["fill"]["kind"],
            "freeform"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_export_gradient_paths_to_svg_and_png() {
        let dir =
            std::env::temp_dir().join(format!("duckx-cli-grad-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("grad_export.duckx");
        let cmds_path = dir.join("cmds.json");
        let svg_path = dir.join("out.svg");
        let png_path = dir.join("out.png");

        std::fs::write(
            &cmds_path,
            serde_json::to_vec(&serde_json::json!([
                {
                    "cmd": "add_rect",
                    "name": "LinearRect",
                    "x": 0.0,
                    "y": 0.0,
                    "width": 100.0,
                    "height": 60.0,
                    "fill": {
                        "kind": "linear",
                        "start": [0.0, 0.5],
                        "end": [1.0, 0.5],
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ]
                    }
                },
                {
                    "cmd": "add_ellipse",
                    "name": "RadialEllipse",
                    "x": 120.0,
                    "y": 0.0,
                    "width": 60.0,
                    "height": 60.0,
                    "fill": {
                        "kind": "radial",
                        "center": [0.5, 0.5],
                        "radius": 0.5,
                        "stops": [
                            { "offset": 0.0, "color": { "r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 1.0, "g": 1.0, "b": 0.0, "a": 1.0 } }
                        ]
                    }
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--create".into(),
            "--commands".into(),
            cmds_path.display().to_string(),
            "--atomic".into(),
        ])
        .unwrap();

        run_args(&[
            "export".into(),
            doc_path.display().to_string(),
            "--out".into(),
            svg_path.display().to_string(),
            "--out".into(),
            png_path.display().to_string(),
            "--scale".into(),
            "1".into(),
            "--padding".into(),
            "0".into(),
        ])
        .unwrap();

        let svg_text = std::fs::read_to_string(&svg_path).unwrap();
        assert!(svg_text.contains("<defs>"), "{svg_text}");
        assert!(svg_text.contains("<linearGradient"), "{svg_text}");
        assert!(svg_text.contains("<radialGradient"), "{svg_text}");

        let png_bytes = std::fs::read(&png_path).unwrap();
        let img = duckx_render::decode_image_bytes(&png_bytes).expect("decode exported png");
        let px = |x: u32, y: u32| -> [u8; 4] {
            let idx = ((y * img.width + x) * 4) as usize;
            [
                img.rgba[idx],
                img.rgba[idx + 1],
                img.rgba[idx + 2],
                img.rgba[idx + 3],
            ]
        };
        let left = px(4, 30);
        let right = px(95, 30);
        assert!(
            left[0] > 200 && left[2] < 40,
            "expected red left, got {left:?}"
        );
        assert!(
            right[2] > 200 && right[0] < 40,
            "expected blue right, got {right:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_add_path_named_group_and_exec_live_without_file_arg() {
        let dir =
            std::env::temp_dir().join(format!("duckx_cli_add_path_group_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("board.duckx");
        let cmds_path = dir.join("cmds.json");

        run_args(&[
            "init".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--force".to_string(),
        ])
        .unwrap();
        std::fs::write(
            &cmds_path,
            serde_json::json!([
                {
                    "cmd": "add_path",
                    "name": "Wave",
                    "d": "M 20 30 C 40 10 60 50 80 30 L 80 60 L 20 60 Z",
                    "x": 100.0,
                    "y": 200.0,
                    "fill": { "r": 0.9, "g": 0.3, "b": 0.2, "a": 1.0 },
                    "as": "w"
                },
                {
                    "cmd": "add_rect",
                    "name": "Dot",
                    "x": 110.0,
                    "y": 210.0,
                    "width": 10.0,
                    "height": 10.0,
                    "as": "d"
                },
                {
                    "cmd": "group_by_keys",
                    "name": "Mascot",
                    "keys": ["$w", "$d"]
                }
            ])
            .to_string(),
        )
        .unwrap();

        run_args(&[
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--commands".to_string(),
            cmds_path.to_string_lossy().to_string(),
            "--atomic".to_string(),
        ])
        .unwrap();

        let inspected = run_args(&[
            "inspect".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--json".to_string(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&inspected).unwrap();
        let items = val["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|i| i["name"] == "Mascot" && i["kind"] == "group")
        );

        // `exec --live` must NOT require a dummy positional `<file.duckx>`.
        let live_err = run_args_structured(&[
            "exec".to_string(),
            "--commands".to_string(),
            cmds_path.to_string_lossy().to_string(),
            "--live".to_string(),
            "--live-target".to_string(),
            "__nonexistent_instance__".to_string(),
        ])
        .unwrap_err();
        assert_ne!(
            live_err.code, "usage",
            "unexpected usage error: {live_err:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subcommand_help_and_schema_cmd_work() {
        for argv in [
            vec!["live", "--help"],
            vec!["schema", "--help"],
            vec!["exec", "--help"],
            vec!["help", "live"],
            vec!["live", "checkpoint", "--help"],
            vec!["exec", "--live", "--help"],
        ] {
            let args: Vec<String> = argv.into_iter().map(str::to_string).collect();
            let out = run_args_structured(&args).expect("help should succeed");
            assert!(out.contains("USAGE:"), "{argv:?} -> {out}", argv = args);
        }

        let cmd_schema = run_args_structured(&[
            "schema".to_string(),
            "--cmd".to_string(),
            "add_path".to_string(),
            "--json".to_string(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&cmd_schema).unwrap();
        assert_eq!(val["cmd"], "add_path");
        assert!(val["required"].as_array().unwrap().iter().any(|v| v == "d"));
        assert!(val["color_format"].as_str().unwrap().contains("#RRGGBB"));

        let missing = run_args_structured(&[
            "schema".to_string(),
            "--cmd".to_string(),
            "no_such_cmd".to_string(),
        ])
        .unwrap_err();
        assert_eq!(missing.code, "not_found");

        let conflict = run_args_structured(&[
            "schema".to_string(),
            "--cmd".to_string(),
            "add_path".to_string(),
            "--kind".to_string(),
            "path".to_string(),
        ])
        .unwrap_err();
        assert_eq!(conflict.code, "usage");
    }

    #[test]
    fn exec_supports_inline_commands_json_and_hex_colors() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_cli_inline_hex_{}_{}",
            std::process::id(),
            duckx_core::live::now_epoch_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("inline.duckx");

        run_args_structured(&["init".to_string(), doc_path.to_string_lossy().to_string()]).unwrap();

        let inline = r##"[{"cmd":"add_rect","name":"Pill","x":10,"y":10,"width":100,"height":40,"corner_radius":12,"fill":"#ff7638"}]"##;
        run_args_structured(&[
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--commands-json".to_string(),
            inline.to_string(),
            "--atomic".to_string(),
        ])
        .unwrap();

        // Also test auto-detecting inline JSON via `--commands`.
        let inline2 = r##"{"cmd":"add_rect","name":"Badge","x":120,"y":10,"width":60,"height":40,"fill":"#00a8ff80"}"##;
        #[cfg_attr(not(feature = "render"), allow(unused_mut))]
        let mut exec_args = vec![
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--commands".to_string(),
            inline2.to_string(),
        ];
        #[cfg(feature = "render")]
        let preview = dir.join("preview.png");
        #[cfg(feature = "render")]
        exec_args.extend([
            "--render".to_string(),
            preview.to_string_lossy().to_string(),
            "--render-bg".to_string(),
            "#ffffff".to_string(),
            "--render-padding".to_string(),
            "12".to_string(),
            "--render-scale".to_string(),
            "2".to_string(),
        ]);
        run_args_structured(&exec_args).unwrap();

        #[cfg(feature = "render")]
        {
            let bytes = std::fs::read(&preview).unwrap();
            assert!(!bytes.is_empty());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_target_aliases_and_exec_aliases_and_ref_selectors() {
        // `--target` and `-t` alias `--live-target` (should fail with `not_found`, not `usage`).
        for flag in ["--target", "-t", "--live-target"] {
            let err = run_args_structured(&[
                "inspect".to_string(),
                flag.to_string(),
                "__nonexistent_instance__".to_string(),
            ])
            .unwrap_err();
            assert_eq!(err.code, "not_found", "flag {flag}: {err:?}");
        }
        let live_err = run_args_structured(&[
            "live".to_string(),
            "ping".to_string(),
            "--live-target".to_string(),
            "__nonexistent_instance__".to_string(),
        ])
        .unwrap_err();
        assert_eq!(live_err.code, "not_found", "{live_err:?}");

        // `exec --critique` returns `aliases`, and follow-up batch can patch via `Group/Child` ref.
        let dir = std::env::temp_dir().join(format!("duckx_cli_alias_ref_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let doc_path = dir.join("doc.duckx");

        let out = run_args_structured(&[
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--create".to_string(),
            "--critique".to_string(),
            "--commands-json".to_string(),
            r#"[{"cmd":"add_rect","name":"Body","width":40,"height":40,"as":"body"},{"cmd":"add_ellipse","name":"Eye","width":10,"height":10,"as":"eye"},{"cmd":"group_by_keys","name":"Mascot","keys":["$body","$eye"],"as":"grp"}]"#.to_string(),
        ])
        .unwrap();
        let val: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(val["aliases"]["body"].as_str().is_some(), "{val}");
        assert!(val["aliases"]["grp"].as_str().is_some(), "{val}");

        run_args_structured(&[
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--commands-json".to_string(),
            r##"{"cmd":"patch_object","key":"Mascot/Body","patch":{"fill":"#ff0000"}}"##
                .to_string(),
        ])
        .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn container_cli_aliases_and_v4_archive_layout() {
        let dir =
            std::env::temp_dir().join(format!("duckx_cli_container_v4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("board.duckx");

        run_args_structured(&[
            "exec".to_string(),
            doc_path.to_string_lossy().to_string(),
            "--create".to_string(),
            "--commands-json".to_string(),
            r#"[
              {"cmd":"add_container","name":"Card","x":10,"y":20,"width":200,"height":100,"as":"c"},
              {"cmd":"add_rect","name":"Item1","width":80,"height":40,"parent_key":"$c","as":"r1"},
              {"cmd":"add_rect","name":"Item2","width":80,"height":40,"parent_key":"$c","as":"r2"},
              {"cmd":"stack_layout","keys":["$r1","$r2"],"direction":"row","gap":12,"padding":16,"container_key":"$c","fit_container":true}
            ]"#
            .to_string(),
        ])
        .unwrap();

        // Both `container` and legacy `frame` query kinds return the container.
        let q_container: serde_json::Value = serde_json::from_str(
            &run_args_structured(&[
                "query".to_string(),
                doc_path.to_string_lossy().to_string(),
                "--kind".to_string(),
                "container".to_string(),
                "--json".to_string(),
            ])
            .unwrap(),
        )
        .unwrap();
        let q_frame: serde_json::Value = serde_json::from_str(
            &run_args_structured(&[
                "query".to_string(),
                doc_path.to_string_lossy().to_string(),
                "--kind".to_string(),
                "frame".to_string(),
                "--json".to_string(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(q_container.as_array().unwrap().len(), 1);
        assert_eq!(q_container, q_frame);

        // Both `add_container` and `add_frame` schema lookups resolve to `add_container`.
        let s_container: serde_json::Value = serde_json::from_str(
            &run_args_structured(&[
                "schema".to_string(),
                "--cmd".to_string(),
                "add_container".to_string(),
                "--json".to_string(),
            ])
            .unwrap(),
        )
        .unwrap();
        let s_frame: serde_json::Value = serde_json::from_str(
            &run_args_structured(&[
                "schema".to_string(),
                "--cmd".to_string(),
                "add_frame".to_string(),
                "--json".to_string(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(s_container["cmd"], "add_container");
        assert_eq!(s_frame["cmd"], "add_container");

        // Verify saved package loads cleanly as v4 and contains a nested `containers/.../container.json` entry.
        let bytes = std::fs::read(&doc_path).unwrap();
        let loaded = duckx_core::load_duckx_package(&bytes).unwrap();
        assert_eq!(loaded.origin, duckx_core::PackageOrigin::V4);
        assert!(loaded.recovery.is_clean(), "{:?}", loaded.recovery);
        let raw = String::from_utf8_lossy(&bytes);
        assert!(
            raw.contains("containers/") && raw.contains("/container.json"),
            "expected nested container.json entry in v4 archive"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_clipboard_copy_cut_paste_across_files() {
        let dir = std::env::temp_dir().join(format!(
            "duckx_cli_clip_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let doc_a = dir.join("a.duckx");
        let doc_b = dir.join("b.duckx");
        let clip = dir.join("item.duckxclip");

        run_args(&["init".into(), doc_a.display().to_string()]).unwrap();
        run_args(&["init".into(), doc_b.display().to_string()]).unwrap();
        let exec_out: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "exec".into(),
                doc_a.display().to_string(),
                "--commands-json".into(),
                r#"[{"cmd":"add_rect","name":"Card","x":10,"y":20,"width":80,"height":40,"as":"r"}]"#.into(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        let key = exec_out[0]["key"]
            .as_str()
            .or_else(|| exec_out["results"][0]["key"].as_str())
            .or_else(|| exec_out["aliases"]["r"].as_str())
            .unwrap_or_else(|| panic!("missing created key in exec output: {exec_out}"))
            .to_string();

        // Copy to .duckxclip
        let copy_out: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "clipboard".into(),
                "copy".into(),
                doc_a.display().to_string(),
                "--keys".into(),
                key.clone(),
                "--out".into(),
                clip.display().to_string(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(copy_out["count"], 1);
        assert!(clip.exists());

        // Paste into doc_b
        let paste_out: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "clipboard".into(),
                "paste".into(),
                doc_b.display().to_string(),
                "--from".into(),
                clip.display().to_string(),
                "--x".into(),
                "100".into(),
                "--y".into(),
                "200".into(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(paste_out["pasted_keys"].as_array().unwrap().len(), 1);

        // Cut from doc_a
        let cut_out: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "clipboard".into(),
                "cut".into(),
                doc_a.display().to_string(),
                "--keys".into(),
                key,
                "--out".into(),
                clip.display().to_string(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(cut_out["count"], 1);
        let inspect_a: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "inspect".into(),
                doc_a.display().to_string(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(inspect_a["objects"], 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "render")]
    #[test]
    fn cli_image_to_ascii_node_renders_and_wires_to_artboard() {
        let dir = temp_dir("image_to_ascii_node");
        let doc_path = dir.join("ascii.duckx");
        let out_txt = dir.join("out.txt");
        run_args(&["init".into(), doc_path.display().to_string()]).unwrap();
        let batch = serde_json::json!([
            { "cmd": "add_node", "name": "Dark", "kind": "color", "params": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "as": "color" },
            { "cmd": "add_node", "name": "ToAscii", "kind": "image_to_ascii", "params": { "width": 10 }, "as": "ascii_node" },
            { "cmd": "add_object", "name": "Board", "kind": "ascii_artboard", "as": "board" },
            { "cmd": "connect_by_keys", "from_key": "$color", "from_socket": "image", "to_key": "$ascii_node", "to_socket": "image" },
            { "cmd": "connect_by_keys", "from_key": "$ascii_node", "from_socket": "text", "to_key": "$board", "to_socket": "text" },
        ]);
        run_args(&[
            "exec".into(),
            doc_path.display().to_string(),
            "--commands".into(),
            batch.to_string(),
            "--out".into(),
            doc_path.display().to_string(),
        ])
        .unwrap();
        let rendered: serde_json::Value = serde_json::from_str(
            &run_args(&[
                "render-node".into(),
                doc_path.display().to_string(),
                "--sink".into(),
                "ToAscii".into(),
                "--out".into(),
                out_txt.display().to_string(),
                "--json".into(),
            ])
            .unwrap(),
        )
        .unwrap();
        assert_eq!(rendered["ok"], true);
        assert_eq!(rendered["kind"], "image_to_ascii");
        assert_eq!(rendered["width"], 10);
        let text = std::fs::read_to_string(&out_txt).unwrap();
        assert!(text.contains('@'));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
