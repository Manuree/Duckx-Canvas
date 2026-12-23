//! JSON-RPC 2.0 MCP stdio server holding an in-memory [`Session`] for live AI editing.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use duckx_core::{
    Command, CommandResult, Document, DuckxSaveSnapshot, FsPolicy, LintOptions, ObjectId,
    Payload, SaveOptions, SavedView, Session, ShareEncodeOptions, Vec2, decode_node_share_code,
    encode_nodes_share_code, flows_text, inspect_document, inspect_flows, inspect_object,
    lint_document, load_duckx_package,
    save_duckx_to_path,
};
use serde_json::{Value, json};

use crate::{CliError, schema_cmd};

/// Startup configuration for [`McpServer`] and [`run_mcp_stdio`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpConfig {
    pub file: Option<PathBuf>,
    pub log: Option<PathBuf>,
    pub fs_policy: FsPolicy,
}

type InlineImage = (String, Vec<u8>);

struct ToolCallResult {
    is_error: bool,
    text: String,
    images: Vec<InlineImage>,
}

impl ToolCallResult {
    fn ok_json(val: Value) -> Self {
        Self {
            is_error: false,
            text: serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
            images: Vec::new(),
        }
    }

    fn ok_with_images(val: Value, images: Vec<InlineImage>) -> Self {
        Self {
            is_error: false,
            text: serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string()),
            images,
        }
    }

    fn err(msg: impl Into<String>) -> Self {
        Self {
            is_error: true,
            text: msg.into(),
            images: Vec::new(),
        }
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Stateful JSON-RPC 2.0 MCP server operating over a single active [`Session`].
pub struct McpServer {
    session: Session,
    file_path: Option<PathBuf>,
    saved_view: Option<SavedView>,
    fs_policy: FsPolicy,
    log_path: Option<PathBuf>,
    rec_seq: u64,
    last_rendered_epoch: Option<u64>,
    checkpoints: BTreeMap<String, Vec<u8>>,
    last_recovery: duckx_core::RecoveryReport,
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

impl McpServer {
    pub fn new() -> Self {
        Self::with_config(McpConfig::default())
    }

    pub fn with_config(config: McpConfig) -> Self {
        Self {
            session: Session::new(Vec2::new(1280.0, 720.0)),
            file_path: config.file,
            saved_view: None,
            fs_policy: config.fs_policy,
            log_path: config.log,
            rec_seq: 0,
            last_rendered_epoch: None,
            checkpoints: BTreeMap::new(),
            last_recovery: duckx_core::RecoveryReport::default(),
        }
    }

    pub fn from_config(config: McpConfig) -> Result<Self, CliError> {
        let initial_file = config.file.clone();
        let mut srv = Self::with_config(McpConfig {
            file: None,
            ..config
        });
        if let Some(path) = initial_file {
            srv.load_from(&path).map_err(|e| {
                if e.contains("filesystem access disabled")
                    || e.contains("escapes allowed directory")
                {
                    CliError::sandbox(e)
                } else {
                    CliError::io(e)
                }
            })?;
        }
        Ok(srv)
    }

    pub fn open(path: &Path) -> Result<Self, CliError> {
        let mut srv = Self::new();
        srv.load_from(path).map_err(CliError::io)?;
        Ok(srv)
    }

    fn stale_render(&self) -> bool {
        self.last_rendered_epoch != Some(self.session.epoch())
    }

    fn sync_status_json(&self) -> Value {
        json!({
            "epoch": self.session.epoch(),
            "dirty": self.session.is_dirty(),
            "stale_render": self.stale_render(),
            "file_path": self.file_path.as_ref().map(|p| p.display().to_string()),
        })
    }

    fn load_from(&mut self, path: &Path) -> Result<(), String> {
        let safe_path = self.fs_policy.check_read(path)?;
        let bytes = std::fs::read(&safe_path)
            .map_err(|e| format!("Failed to read `{}`: {e}", path.display()))?;
        let loaded = load_duckx_package(&bytes)
            .map_err(|e| format!("Failed to parse `{}`: {e}", path.display()))?;
        self.session = Session::new(Vec2::new(1280.0, 720.0));
        self.session.replace_document(loaded.document);
        self.session.select_set(loaded.selection);
        self.session.mark_saved();
        self.saved_view = loaded.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        });
        self.file_path = Some(safe_path);
        self.last_rendered_epoch = None;
        self.checkpoints.clear();
        self.last_recovery = loaded.recovery;
        Ok(())
    }

    fn save_to(&mut self, target: &Path) -> Result<PathBuf, String> {
        let safe_target = self.fs_policy.check_write(target)?;
        let options = SaveOptions {
            view: self.saved_view,
            selection: self.session.selection().iter().collect(),
            app_name: Some("duckx-cli-mcp".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        save_duckx_to_path(&safe_target, self.session.document(), options)
            .map_err(|e| format!("Failed to save `{}`: {e}", safe_target.display()))?;
        self.session.mark_saved();
        self.file_path = Some(safe_target.clone());
        Ok(safe_target)
    }

    fn append_journal(&mut self, tool: &str, args: &Value, res: &ToolCallResult, elapsed_ms: f64) {
        let Some(log_path) = &self.log_path else {
            return;
        };
        self.rec_seq += 1;
        if let Some(parent) = log_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let summary = res.text.lines().next().unwrap_or("");
        let entry = json!({
            "rec": format!("r{}", self.rec_seq),
            "tool": tool,
            "epoch": self.session.epoch(),
            "ms": (elapsed_ms * 100.0).round() / 100.0,
            "ok": !res.is_error,
            "dirty": self.session.is_dirty(),
            "stale_render": self.stale_render(),
            "images": if res.is_error { 0 } else { res.images.len() },
            "args": args,
            "summary": summary,
        });
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(file, "{entry}");
        }
    }

    /// Processes a single JSON-RPC 2.0 line and returns an encoded response line (or `None` for notifications).
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                return Some(serde_json::to_string(&err).unwrap_or_default());
            }
        };

        let id = req.get("id").cloned()?;
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "duckx-cli",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let t0 = Instant::now();
                let res = self.call_tool(name, &args);
                self.append_journal(name, &args, &res, t0.elapsed().as_secs_f64() * 1000.0);

                let mut content = vec![json!({ "type": "text", "text": res.text })];
                if !res.is_error {
                    for (mime, bytes) in res.images {
                        if !bytes.is_empty() {
                            content.push(json!({
                                "type": "image",
                                "data": base64_encode(&bytes),
                                "mimeType": mime,
                            }));
                        }
                    }
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": content,
                        "isError": res.is_error,
                    }
                })
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: `{other}`")
                }
            }),
        };
        Some(serde_json::to_string(&resp).unwrap_or_default())
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> ToolCallResult {
        match name {
            "document" => self.tool_document(args),
            "exec" => self.tool_exec(args),
            "inspect" => self.tool_inspect(args),
            "tx" => self.tool_tx(args),
            #[cfg(feature = "render")]
            "export" => self.tool_export(args),
            #[cfg(feature = "render")]
            "render_node" => self.tool_render_node(args),
            other => ToolCallResult::err(format!("Unknown tool `{other}`")),
        }
    }

    fn tool_document(&mut self, args: &Value) -> ToolCallResult {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match action {
            "new" => {
                let bound_path = match args.get("path").and_then(Value::as_str) {
                    Some(p) => match self.fs_policy.check_write(Path::new(p)) {
                        Ok(checked) => Some(checked),
                        Err(e) => return ToolCallResult::err(e),
                    },
                    None => None,
                };
                self.session = Session::new(Vec2::new(1280.0, 720.0));
                self.session.replace_document(Document::new());
                self.saved_view = None;
                self.file_path = bound_path;
                self.last_rendered_epoch = None;
                self.checkpoints.clear();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "new",
                    "sync": self.sync_status_json(),
                }))
            }
            "open" => {
                let Some(path) = args.get("path").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `path` for `document.open`");
                };
                if let Err(e) = self.load_from(Path::new(path)) {
                    return ToolCallResult::err(e);
                }
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "open",
                    "objects": self.session.document().object_count(),
                    "connections": self.session.document().connection_count(),
                    "sync": self.sync_status_json(),
                    "recovery": self.last_recovery,
                }))
            }
            "save" => {
                let target = args
                    .get("path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .or_else(|| self.file_path.clone());
                let Some(target) = target else {
                    return ToolCallResult::err("No active file path; pass `path`");
                };
                match self.save_to(&target) {
                    Ok(saved) => ToolCallResult::ok_json(json!({
                        "ok": true,
                        "action": "save",
                        "path": saved.display().to_string(),
                        "sync": self.sync_status_json(),
                    })),
                    Err(e) => ToolCallResult::err(e),
                }
            }
            other => ToolCallResult::err(format!(
                "Unknown `document` action `{other}` (expected new, open, save)"
            )),
        }
    }

    fn tool_exec(&mut self, args: &Value) -> ToolCallResult {
        let Some(cmds_val) = args.get("commands").cloned() else {
            return ToolCallResult::err("Missing `commands` array");
        };
        let commands: Vec<Command> = match serde_json::from_value(cmds_val) {
            Ok(c) => c,
            Err(e) => return ToolCallResult::err(format!("Invalid commands: {e}")),
        };
        let atomic = args.get("atomic").and_then(Value::as_bool).unwrap_or(true);
        let sync_metrics = args
            .get("sync_metrics")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let save = args.get("save").and_then(Value::as_bool).unwrap_or(false);
        let run_lint = args.get("lint").and_then(Value::as_bool).unwrap_or(false);

        #[cfg(not(feature = "render"))]
        {
            if sync_metrics {
                return ToolCallResult::err(
                    "`sync_metrics` requires the `render` feature on `duckx-cli`",
                );
            }
            if args.get("preview").is_some_and(|v| !v.is_null() && *v != Value::Bool(false)) {
                return ToolCallResult::err(
                    "`preview` requires the `render` feature on `duckx-cli`",
                );
            }
        }

        let results = if atomic {
            self.session.dispatch_batch_atomic_with_policy(
                commands,
                Some("mcp".to_string()),
                &self.fs_policy,
            )
        } else {
            self.session
                .dispatch_batch_with_policy(commands, &self.fs_policy)
        };
        let results = match results {
            Ok(r) => r,
            Err(e) => return ToolCallResult::err(e),
        };

        #[cfg(feature = "render")]
        if sync_metrics {
            let mut measurer =
                duckx_render::CosmicTextMeasurer::new("Google Sans", crate::discover_fonts_near_cwd());
            let _ = self.session.sync_all_ascii_metrics(&mut measurer);
        }

        let mut created_bounds = serde_json::Map::new();
        {
            let doc = self.session.document();
            let mut record_key = |key: &str| {
                if let Some(id) = doc.object_by_key(key)
                    && let Some(item) = inspect_object(doc, id, false)
                {
                    created_bounds.insert(
                        key.to_string(),
                        json!({
                            "name": item.name,
                            "kind": item.kind,
                            "bounds": item.bounds,
                        }),
                    );
                }
            };
            for res in &results {
                match res {
                    CommandResult::ObjectCreated { key } => record_key(key),
                    CommandResult::ObjectsCreated { keys } => {
                        for k in keys {
                            record_key(k);
                        }
                    }
                    _ => {}
                }
            }
        }

        let saved_path = if save {
            let Some(target) = self.file_path.clone() else {
                return ToolCallResult::err("`save: true` requested, but no file path is bound");
            };
            match self.save_to(&target) {
                Ok(p) => Some(p.display().to_string()),
                Err(e) => return ToolCallResult::err(e),
            }
        } else {
            None
        };

        let lint_val = if run_lint {
            let rep = lint_document(self.session.document(), &LintOptions::default());
            Some(json!({
                "ok": rep.ok,
                "error_count": rep.error_count,
                "warning_count": rep.warning_count,
                "summary": rep.summary_text(),
                "findings": rep.findings,
            }))
        } else {
            None
        };

        #[allow(unused_mut)]
        let mut images: Vec<InlineImage> = Vec::new();
        #[allow(unused_mut)]
        let mut preview_val: Option<Value> = None;

        #[cfg(feature = "render")]
        if let Some(prev_cfg) = args.get("preview")
            && !prev_cfg.is_null()
            && *prev_cfg != Value::Bool(false)
        {
            let prev_obj = if prev_cfg.is_object() {
                prev_cfg.clone()
            } else {
                json!({})
            };
            match self.render_export_args(&prev_obj, true) {
                Ok((info, maybe_img)) => {
                    preview_val = Some(info);
                    if let Some(img) = maybe_img {
                        images.push(img);
                    }
                }
                Err(e) => return ToolCallResult::err(e),
            }
        }

        let mut payload = json!({
            "ok": true,
            "sync": self.sync_status_json(),
            "results": results,
            "created_bounds": Value::Object(created_bounds),
        });
        if let Some(sp) = saved_path {
            payload["saved_path"] = Value::String(sp);
        }
        if let Some(lv) = lint_val {
            payload["lint"] = lv;
        }
        if let Some(pv) = preview_val {
            payload["preview"] = pv;
        }

        ToolCallResult::ok_with_images(payload, images)
    }

    fn tool_inspect(&self, args: &Value) -> ToolCallResult {
        let mode = args
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("summary");

        match mode {
            "summary" | "full" => {
                let full = mode == "full"
                    || args.get("full").and_then(Value::as_bool).unwrap_or(false);
                let report = inspect_document(self.session.document(), full);
                let mut val = match serde_json::to_value(report) {
                    Ok(v) => v,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                val["sync"] = self.sync_status_json();
                ToolCallResult::ok_json(val)
            }
            "get" => {
                let Some(keys) = args.get("keys").and_then(Value::as_array) else {
                    return ToolCallResult::err("Missing `keys` array for `inspect.get`");
                };
                let doc = self.session.document();
                let mut out = Vec::with_capacity(keys.len());
                for k_val in keys {
                    let Some(k) = k_val.as_str() else {
                        return ToolCallResult::err("`keys` entries must be strings");
                    };
                    let Some(id) = doc.object_by_key(k) else {
                        return ToolCallResult::err(format!("Object key `{k}` not found"));
                    };
                    if let Some(item) = inspect_object(doc, id, true) {
                        out.push(item);
                    }
                }
                match serde_json::to_value(out) {
                    Ok(v) => ToolCallResult::ok_json(v),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "query" => {
                let doc = self.session.document();
                let kind = args.get("kind").and_then(Value::as_str);
                let name_substr = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase);
                let parent = args.get("parent").and_then(Value::as_str);
                let full = args.get("full").and_then(Value::as_bool).unwrap_or(false);
                let rect = match args.get("in_rect") {
                    Some(v) if !v.is_null() => {
                        let Some(arr) = v.as_array().filter(|a| a.len() == 4) else {
                            return ToolCallResult::err("`in_rect` must be [x, y, w, h]");
                        };
                        let (Some(x), Some(y), Some(w), Some(h)) = (
                            arr[0].as_f64(),
                            arr[1].as_f64(),
                            arr[2].as_f64(),
                            arr[3].as_f64(),
                        ) else {
                            return ToolCallResult::err("`in_rect` must contain finite numbers");
                        };
                        Some(duckx_core::Aabb {
                            min: Vec2::new(x as f32, y as f32),
                            max: Vec2::new((x + w.max(0.0)) as f32, (y + h.max(0.0)) as f32),
                        })
                    }
                    _ => None,
                };
                let candidates = match rect {
                    Some(r) => doc.query_viewport(r),
                    None => doc.stack_order(),
                };
                let mut matched = Vec::new();
                for id in candidates {
                    let Some(item) = inspect_object(doc, id, full) else {
                        continue;
                    };
                    if let Some(kf) = kind
                        && !crate::matches_kind_filter(&item.kind, kf)
                    {
                        continue;
                    }
                    if let Some(nf) = &name_substr
                        && !item.name.to_ascii_lowercase().contains(nf)
                    {
                        continue;
                    }
                    if let Some(pf) = parent {
                        let ok = if matches!(pf, "root" | "none") {
                            item.parent_key.is_none()
                        } else {
                            item.parent_key.as_deref() == Some(pf)
                        };
                        if !ok {
                            continue;
                        }
                    }
                    matched.push(item);
                }
                match serde_json::to_value(matched) {
                    Ok(v) => ToolCallResult::ok_json(v),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "lint" => {
                let mut opts = LintOptions::default();
                if let Some(v) = args.get("check_overlap").and_then(Value::as_bool) {
                    opts.check_sibling_overlap = v;
                }
                if let Some(v) = args.get("check_overflow").and_then(Value::as_bool) {
                    opts.check_frame_overflow = v;
                }
                let report = lint_document(self.session.document(), &opts);
                ToolCallResult::ok_json(json!({
                    "ok": report.ok,
                    "error_count": report.error_count,
                    "warning_count": report.warning_count,
                    "summary": report.summary_text(),
                    "findings": report.findings,
                    "sync": self.sync_status_json(),
                }))
            }
            "schema" => {
                let mut cli_args = Vec::new();
                if let Some(kind) = args.get("kind").and_then(Value::as_str) {
                    cli_args.push("--kind".to_string());
                    cli_args.push(kind.to_string());
                }
                match schema_cmd::cmd_schema(&cli_args)
                    .map_err(|e| e.message)
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string()))
                {
                    Ok(v) => ToolCallResult::ok_json(v),
                    Err(e) => ToolCallResult::err(e),
                }
            }
            "sockets" => {
                let Some(kind) = args.get("kind").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `kind` for `inspect.sockets`");
                };
                match schema_cmd::cmd_sockets(&[
                    "--kind".to_string(),
                    kind.to_string(),
                    "--json".to_string(),
                ])
                .map_err(|e| e.message)
                .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string()))
                {
                    Ok(v) => ToolCallResult::ok_json(v),
                    Err(e) => ToolCallResult::err(e),
                }
            }
            "share_encode" => {
                let doc = self.session.document();
                let keep_local_paths = args
                    .get("keep_local_paths")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let selection: Vec<ObjectId> = match args.get("keys") {
                    Some(v) if !v.is_null() => {
                        let Some(arr) = v.as_array() else {
                            return ToolCallResult::err(
                                "`keys` must be an array of object key strings",
                            );
                        };
                        let mut out = Vec::with_capacity(arr.len());
                        for item in arr {
                            let Some(k) = item.as_str() else {
                                return ToolCallResult::err("`keys` entries must be strings");
                            };
                            let Some(id) = doc.object_by_key(k) else {
                                return ToolCallResult::err(format!("Object key `{k}` not found"));
                            };
                            out.push(id);
                        }
                        out
                    }
                    _ => doc
                        .stack_order()
                        .into_iter()
                        .filter(|&id| matches!(doc.object_payload(id), Some(Payload::Node(_))))
                        .collect(),
                };
                match encode_nodes_share_code(
                    doc,
                    &selection,
                    ShareEncodeOptions { keep_local_paths },
                ) {
                    Ok(out) => match serde_json::to_value(out) {
                        Ok(v) => ToolCallResult::ok_json(v),
                        Err(e) => ToolCallResult::err(e.to_string()),
                    },
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "share_decode" => {
                let Some(code) = args.get("code").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `code` for `inspect.share_decode`");
                };
                match decode_node_share_code(code) {
                    Ok(graph) => ToolCallResult::ok_json(crate::shared_graph_summary_json(&graph)),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "flows" => {
                let flows = inspect_flows(self.session.document());
                if args.get("text").and_then(Value::as_bool).unwrap_or(false) {
                    return ToolCallResult::ok_json(json!({ "text": flows_text(&flows) }));
                }
                match serde_json::to_value(flows) {
                    Ok(v) => ToolCallResult::ok_json(json!({ "flows": v })),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            other => ToolCallResult::err(format!(
                "Unknown inspect mode `{other}` (expected summary, full, get, query, lint, schema, sockets, flows, share_encode, share_decode)"
            )),
        }
    }

    fn tool_tx(&mut self, args: &Value) -> ToolCallResult {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let tag = args
            .get("tag")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default");

        match action {
            "undo" => {
                let changed = self.session.undo();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "undo",
                    "changed": changed,
                    "sync": self.sync_status_json(),
                }))
            }
            "redo" => {
                let changed = self.session.redo();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "redo",
                    "changed": changed,
                    "sync": self.sync_status_json(),
                }))
            }
            "checkpoint" => {
                let options = SaveOptions {
                    view: self.saved_view,
                    selection: self.session.selection().iter().collect(),
                    app_name: Some("duckx-cli-mcp-checkpoint".to_string()),
                    app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
                };
                let bytes = match DuckxSaveSnapshot::capture(self.session.document(), options)
                    .encode_bytes()
                {
                    Ok(b) => b,
                    Err(e) => return ToolCallResult::err(format!("Checkpoint failed: {e}")),
                };
                let byte_len = bytes.len();
                self.checkpoints.insert(tag.to_string(), bytes);
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "checkpoint",
                    "tag": tag,
                    "bytes": byte_len,
                    "sync": self.sync_status_json(),
                }))
            }
            "rollback" => {
                let Some(bytes) = self.checkpoints.get(tag).cloned() else {
                    return ToolCallResult::err(format!("Unknown checkpoint tag `{tag}`"));
                };
                let loaded = match load_duckx_package(&bytes) {
                    Ok(l) => l,
                    Err(e) => return ToolCallResult::err(format!("Corrupt checkpoint `{tag}`: {e}")),
                };
                self.session = Session::new(Vec2::new(1280.0, 720.0));
                self.session.replace_document(loaded.document);
                self.session.select_set(loaded.selection);
                self.session.mark_dirty();
                self.last_rendered_epoch = None;
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "rollback",
                    "tag": tag,
                    "objects": self.session.document().object_count(),
                    "sync": self.sync_status_json(),
                }))
            }
            "list_checkpoints" => {
                let tags: Vec<&String> = self.checkpoints.keys().collect();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "tags": tags,
                }))
            }
            other => ToolCallResult::err(format!(
                "Unknown tx action `{other}` (expected undo, redo, checkpoint, rollback, list_checkpoints)"
            )),
        }
    }

    #[cfg(feature = "render")]
    fn resolve_export_targets(&self, args: &Value) -> Result<Vec<ObjectId>, String> {
        let mut target_ids = Vec::new();
        let has_frame = args.get("frame").and_then(Value::as_str).is_some();
        let has_keys = args.get("keys").and_then(Value::as_array).is_some();
        if has_frame && has_keys {
            return Err("`frame` and `keys` are mutually exclusive".to_string());
        }
        if let Some(frame_sel) = args.get("frame").and_then(Value::as_str) {
            let fid = crate::resolve_frame_selector(self.session.document(), frame_sel)
                .map_err(|e| e.message)?;
            target_ids.push(fid);
        } else if let Some(keys) = args.get("keys").and_then(Value::as_array) {
            for k_val in keys {
                let k = k_val.as_str().ok_or("`keys` entries must be strings")?;
                let id = self
                    .session
                    .document()
                    .object_by_key(k)
                    .ok_or_else(|| format!("Object key `{k}` not found"))?;
                target_ids.push(id);
            }
        }
        Ok(target_ids)
    }

    #[cfg(feature = "render")]
    fn render_export_args(
        &mut self,
        args: &Value,
        default_inline: bool,
    ) -> Result<(Value, Option<InlineImage>), String> {
        let target_ids = self.resolve_export_targets(args)?;
        let scale = args.get("scale").and_then(Value::as_f64).map(|v| v as f32);
        let padding = args
            .get("padding")
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .unwrap_or(0.0);
        let background = match args.get("bg").and_then(Value::as_str) {
            Some(bg) => crate::parse_hex_color(bg).map_err(|e| e.message)?,
            None => None,
        };
        let inline_image = args
            .get("inline_image")
            .and_then(Value::as_bool)
            .unwrap_or(default_inline);

        let mut out_paths: Vec<String> = Vec::new();
        if let Some(p) = args.get("out").and_then(Value::as_str) {
            out_paths.push(p.to_string());
        }
        if let Some(arr) = args.get("paths").and_then(Value::as_array) {
            for v in arr {
                let s = v.as_str().ok_or("`paths` entries must be strings")?;
                if !out_paths.iter().any(|existing| existing == s) {
                    out_paths.push(s.to_string());
                }
            }
        }

        if out_paths.is_empty() && !inline_image {
            return Err("Specify `out` / `paths` or keep `inline_image: true`".to_string());
        }

        let fonts = crate::discover_fonts_near_cwd();
        if out_paths.is_empty() {
            let opts = duckx_render::DocumentRasterOptions {
                format: duckx_render::RasterFormat::Png,
                extra_fonts: &fonts,
                scale,
                padding,
                background,
                include_cards_and_frames: true,
                ..duckx_render::DocumentRasterOptions::default()
            };
            let output = duckx_render::rasterize_document_objects(
                self.session.document(),
                &target_ids,
                &opts,
            )?;
            self.last_rendered_epoch = Some(self.session.epoch());
            let info = json!({
                "ok": true,
                "width": output.pixel_width,
                "height": output.pixel_height,
                "bytes": output.encoded_bytes.len(),
                "inline": true,
            });
            return Ok((info, Some(("image/png".to_string(), output.encoded_bytes))));
        }

        let mut validated = Vec::with_capacity(out_paths.len());
        for p in &out_paths {
            let safe = self.fs_policy.check_write(Path::new(p))?;
            let fmt = crate::format_from_path(&safe).map_err(|e| e.message)?;
            validated.push((p.clone(), safe, fmt));
        }

        let mut written = Vec::with_capacity(validated.len());
        let mut first_image: Option<InlineImage> = None;
        for (raw, safe, fmt) in validated {
            let opts = duckx_render::DocumentRasterOptions {
                format: fmt,
                extra_fonts: &fonts,
                scale,
                padding,
                background,
                include_cards_and_frames: true,
                ..duckx_render::DocumentRasterOptions::default()
            };
            let output = duckx_render::rasterize_document_objects(
                self.session.document(),
                &target_ids,
                &opts,
            )?;
            if let Some(parent) = safe.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&safe, &output.encoded_bytes).map_err(|e| e.to_string())?;
            if inline_image && first_image.is_none() {
                if matches!(
                    fmt,
                    duckx_render::RasterFormat::Png
                        | duckx_render::RasterFormat::Jpeg
                        | duckx_render::RasterFormat::WebP
                ) {
                    first_image =
                        Some((mime_for_format(fmt).to_string(), output.encoded_bytes.clone()));
                } else if let Ok(decoded) = duckx_render::decode_image_bytes(&output.encoded_bytes)
                    && let Ok(png) = duckx_render::encode_png(&decoded)
                {
                    first_image = Some(("image/png".to_string(), png));
                }
            }
            written.push(json!({
                "width": output.pixel_width,
                "height": output.pixel_height,
                "bytes": output.encoded_bytes.len(),
                "out": raw,
            }));
        }
        self.last_rendered_epoch = Some(self.session.epoch());

        let summary = if written.len() == 1 {
            let mut one = written.into_iter().next().unwrap();
            one["ok"] = Value::Bool(true);
            one
        } else {
            json!({ "ok": true, "outputs": written })
        };
        Ok((summary, first_image))
    }

    #[cfg(feature = "render")]
    fn tool_export(&mut self, args: &Value) -> ToolCallResult {
        match self.render_export_args(args, true) {
            Ok((mut info, maybe_img)) => {
                info["sync"] = self.sync_status_json();
                let images = maybe_img.into_iter().collect();
                ToolCallResult::ok_with_images(info, images)
            }
            Err(e) => ToolCallResult::err(e),
        }
    }

    #[cfg(feature = "render")]
    fn tool_render_node(&mut self, args: &Value) -> ToolCallResult {
        let out_path = args.get("out").and_then(Value::as_str);
        let sink = args.get("sink").and_then(Value::as_str);
        let format_arg = args.get("format").and_then(Value::as_str);
        let inline_image = args
            .get("inline_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        if out_path.is_none() && !inline_image {
            return ToolCallResult::err("Specify `out` or keep `inline_image: true`");
        }

        let explicit_format = match format_arg {
            Some(raw) => match duckx_core::OutputImageFormat::parse(raw) {
                Some(f) => Some(f),
                None => {
                    return ToolCallResult::err(format!(
                        "Unsupported format `{raw}` (expected png, jpeg, tiff, exr, webp, bmp, tga, qoi, hdr, or pnm)"
                    ));
                }
            },
            None => None,
        };

        let sink_id = match crate::find_sink(self.session.document(), sink) {
            Ok(id) => id,
            Err(e) => return ToolCallResult::err(e.message),
        };
        let sink_format = match self.session.document().object_payload(sink_id) {
            Some(duckx_core::Payload::Node(node)) => match &node.params {
                duckx_core::NodeParams::ImageOutput(settings) => settings.format,
                _ => duckx_core::OutputImageFormat::Png,
            },
            _ => duckx_core::OutputImageFormat::Png,
        };

        let (format, safe_out) = match out_path {
            Some(p) => {
                let safe = match self.fs_policy.check_write(Path::new(p)) {
                    Ok(s) => s,
                    Err(e) => return ToolCallResult::err(e),
                };
                let fmt = match explicit_format {
                    Some(f) => f,
                    None if safe.extension().is_some() => match crate::output_format_from_path(&safe) {
                        Ok(f) => f,
                        Err(e) => return ToolCallResult::err(e.message),
                    },
                    None => sink_format,
                };
                (fmt, Some(safe))
            }
            None => (explicit_format.unwrap_or(sink_format), None),
        };

        let fonts = crate::discover_fonts_near_cwd();
        let Some(snapshot) = duckx_render::NodeEvalSnapshot::capture_with_fonts(
            self.session.document(),
            sink_id,
            duckx_render::EvalResolution::Full,
            None,
            |_| None,
            &fonts,
        ) else {
            return ToolCallResult::err("Selected node is not a valid ImageOutput sink");
        };
        let decoded = match duckx_render::eval_snapshot_blocking(&snapshot, None) {
            Ok(d) => d,
            Err(e) => return ToolCallResult::err(e),
        };
        let encoded = match duckx_render::encode_image(
            &decoded,
            format,
            &duckx_render::ImageEncodeOptions::default(),
        ) {
            Ok(b) => b,
            Err(e) => return ToolCallResult::err(e),
        };

        if let Some(safe) = &safe_out {
            if let Some(parent) = safe.parent()
                && !parent.as_os_str().is_empty()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                return ToolCallResult::err(e.to_string());
            }
            if let Err(e) = std::fs::write(safe, &encoded) {
                return ToolCallResult::err(e.to_string());
            }
        }
        self.last_rendered_epoch = Some(self.session.epoch());

        let byte_len = encoded.len();
        let images = if inline_image {
            if format.is_web_previewable() {
                vec![(format.mime_type().to_string(), encoded)]
            } else {
                let png = match duckx_render::encode_png(&decoded) {
                    Ok(p) => p,
                    Err(e) => return ToolCallResult::err(e),
                };
                vec![("image/png".to_string(), png)]
            }
        } else {
            Vec::new()
        };
        let mut info = json!({
            "ok": true,
            "format": format.as_str(),
            "width": decoded.width,
            "height": decoded.height,
            "channels": decoded.channel_count(),
            "has_alpha": decoded.has_transparency(),
            "custom_channels": decoded.extra_channel_names(),
            "bytes": byte_len,
            "sync": self.sync_status_json(),
        });
        if let Some(raw) = out_path {
            info["out"] = Value::String(raw.to_string());
        }
        ToolCallResult::ok_with_images(info, images)
    }
}

#[cfg(feature = "render")]
fn mime_for_format(format: duckx_render::RasterFormat) -> &'static str {
    match format {
        duckx_render::RasterFormat::Png => "image/png",
        duckx_render::RasterFormat::Jpeg => "image/jpeg",
        duckx_render::RasterFormat::WebP => "image/webp",
        duckx_render::RasterFormat::Bmp => "image/bmp",
        duckx_render::RasterFormat::Tga => "image/x-targa",
        duckx_render::RasterFormat::Qoi => "image/qoi",
        duckx_render::RasterFormat::Tiff => "image/tiff",
    }
}

fn tool_definitions() -> Vec<Value> {
    #[allow(unused_mut)]
    let mut tools = vec![
        json!({
            "name": "document",
            "description": "Manage active .duckx document (`new`, `open`, `save`).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["new", "open", "save"] },
                    "path": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "exec",
            "description": "Execute JSON command batch with $alias refs; optionally lint, save, and render inline preview in one turn.\nKey cmds: add_frame, add_rect, add_ellipse, add_text, add_line, add_node (kind noise is a procedural image), add_object, patch_object, place_relative(key,anchor_key,relation,gap,align), stack_layout(keys,direction,gap,padding,frame_key,fit_frame), connect_by_keys. Bind with \"as\":\"a\", ref with \"$a\".",
            "inputSchema": {
                "type": "object",
                "required": ["commands"],
                "properties": {
                    "commands": { "type": "array" },
                    "atomic": { "type": "boolean" },
                    "sync_metrics": { "type": "boolean" },
                    "lint": { "type": "boolean" },
                    "save": { "type": "boolean" },
                    "preview": { "type": ["object", "boolean"] }
                }
            }
        }),
        json!({
            "name": "inspect",
            "description": "Read-only document/object query, deterministic layout linter, schema/socket catalog (includes kind noise), flow relationship graph (`flows`, add `text: true` for one line per edge), or node share encode/decode.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["summary", "full", "get", "query", "lint", "schema", "sockets", "flows", "share_encode", "share_decode"]
                    },
                    "text": { "type": "boolean" },
                    "keys": { "type": "array", "items": { "type": "string" } },
                    "kind": { "type": "string" },
                    "name": { "type": "string" },
                    "parent": { "type": "string" },
                    "in_rect": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "full": { "type": "boolean" },
                    "check_overlap": { "type": "boolean" },
                    "check_overflow": { "type": "boolean" },
                    "code": { "type": "string" },
                    "keep_local_paths": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "tx",
            "description": "Undo/redo or CoW checkpoint/rollback snapshots on the active session.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["undo", "redo", "checkpoint", "rollback", "list_checkpoints"]
                    },
                    "tag": { "type": "string" }
                }
            }
        }),
    ];
    #[cfg(feature = "render")]
    {
        tools.push(json!({
            "name": "export",
            "description": "Render canvas/Frame to PNG/JPG/WebP/BMP/TGA/QOI/TIFF file(s) and/or inline base64 image block. A Noise node in the document does not block this. Render the noise image with render_node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" } },
                    "frame": { "type": "string" },
                    "keys": { "type": "array", "items": { "type": "string" } },
                    "scale": { "type": "number" },
                    "padding": { "type": "number" },
                    "bg": { "type": "string" },
                    "inline_image": { "type": "boolean" }
                }
            }
        }));
        tools.push(json!({
            "name": "render_node",
            "description": "Evaluate an ImageOutput sink, including a Noise node (kind noise), and return an inline image, channel info, and/or write to `out` (png, jpeg, tiff, exr, webp, bmp, tga, qoi, hdr, pnm).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sink": { "type": "string" },
                    "out": { "type": "string" },
                    "format": { "type": "string", "enum": ["png", "jpeg", "tiff", "exr", "webp", "bmp", "tga", "qoi", "hdr", "pnm"] },
                    "inline_image": { "type": "boolean" }
                }
            }
        }));
    }
    let _ = std::marker::PhantomData::<ObjectId>;
    tools
}

pub fn parse_mcp_args(args: &[String]) -> Result<McpConfig, CliError> {
    parse_mcp_args_with_env(args, std::env::var("DUCKX_MCP_LOG").ok())
}

fn parse_mcp_args_with_env(args: &[String], env_log: Option<String>) -> Result<McpConfig, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut log: Option<PathBuf> = env_log
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut no_fs = false;
    let mut allow_dir: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--file" | "-f" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--file`"))?;
                file = Some(PathBuf::from(v));
            }
            "--log" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--log`"))?;
                log = Some(PathBuf::from(v));
            }
            "--no-fs" => no_fs = true,
            "--allow-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--allow-dir`"))?;
                allow_dir = Some(PathBuf::from(v));
            }
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!("Unknown flag `{arg}` for `mcp`")));
            }
            arg => {
                if file.is_none() {
                    file = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `mcp`",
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

    let fs_policy = if no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = allow_dir {
        FsPolicy::AllowDir(dir)
    } else {
        FsPolicy::Unrestricted
    };

    Ok(McpConfig {
        file,
        log,
        fs_policy,
    })
}

/// Runs the blocking JSON-RPC 2.0 MCP server on stdin/stdout.
pub fn run_mcp_stdio(config: McpConfig) -> Result<(), CliError> {
    let mut server = McpServer::from_config(config)?;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line_res in stdin.lock().lines() {
        let line = line_res.map_err(|e| CliError::io(format!("stdin read failed: {e}")))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = server.handle_line(trimmed) {
            writeln!(stdout, "{resp}")
                .map_err(|e| CliError::io(format!("stdout write failed: {e}")))?;
            stdout
                .flush()
                .map_err(|e| CliError::io(format!("stdout flush failed: {e}")))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(srv: &mut McpServer, id: u64, name: &str, args: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        });
        serde_json::from_str(&srv.handle_line(&req.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn mcp_server_fused_exec_inspect_tx_sandbox_and_journal_work() {
        let dir = std::env::temp_dir().join(format!("duckx_mcp_v2_{}", std::process::id()));
        let inside = dir.join("ws");
        let outside = dir.join("outside");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let doc_path = inside.join("mcp.duckx");
        let log_path = inside.join("mcp.jsonl");

        let mut srv = McpServer::with_config(McpConfig {
            file: None,
            log: Some(log_path.clone()),
            fs_policy: FsPolicy::AllowDir(inside.clone()),
        });

        let init: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "duckx-cli");
        assert!(
            srv.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );

        let list: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
                .unwrap(),
        )
        .unwrap();
        let tool_names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(tool_names.contains(&"document"));
        assert!(tool_names.contains(&"exec"));
        assert!(tool_names.contains(&"inspect"));
        assert!(tool_names.contains(&"tx"));

        // Bind a file inside allowed dir
        let new_resp = call(
            &mut srv,
            3,
            "document",
            json!({ "action": "new", "path": doc_path.display().to_string() }),
        );
        assert_eq!(new_resp["result"]["isError"], false);

        // Save outside allowed dir is rejected
        let escape_save = call(
            &mut srv,
            4,
            "document",
            json!({ "action": "save", "path": outside.join("bad.duckx").display().to_string() }),
        );
        assert_eq!(escape_save["result"]["isError"], true);

        // Exec with lint, save, and (under render) inline preview in 1 turn
        #[allow(unused_mut)]
        let mut exec_args = json!({
            "commands": [
                { "cmd": "add_frame", "name": "Card", "width": 200.0, "height": 120.0, "stroke_width": 0.0, "as": "f" },
                { "cmd": "add_rect", "name": "R", "x": 20.0, "y": 20.0, "width": 50.0, "height": 50.0, "parent_key": "$f", "as": "r" }
            ],
            "lint": true,
            "save": true
        });
        #[cfg(feature = "render")]
        {
            exec_args["preview"] = json!({ "frame": "Card", "padding": 8.0, "bg": "#112233" });
        }
        let exec_resp = call(&mut srv, 5, "exec", exec_args);
        assert_eq!(exec_resp["result"]["isError"], false, "{exec_resp}");
        assert!(doc_path.exists());
        let exec_body: Value =
            serde_json::from_str(exec_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(exec_body["lint"]["ok"], true);
        assert_eq!(exec_body["sync"]["dirty"], false);
        assert_eq!(exec_body["created_bounds"].as_object().unwrap().len(), 2);
        #[cfg(feature = "render")]
        {
            assert_eq!(exec_resp["result"]["content"][1]["type"], "image");
            assert_eq!(exec_resp["result"]["content"][1]["mimeType"], "image/png");
            assert_eq!(exec_body["sync"]["stale_render"], false);
        }

        // Checkpoint -> mutate -> rollback preserves checkpoint state
        let cp = call(&mut srv, 6, "tx", json!({ "action": "checkpoint", "tag": "v1" }));
        assert_eq!(cp["result"]["isError"], false);

        let add2 = call(
            &mut srv,
            7,
            "exec",
            json!({ "commands": [{ "cmd": "add_rect", "name": "Temp", "width": 30.0, "height": 30.0 }] }),
        );
        assert_eq!(add2["result"]["isError"], false);

        let q1 = call(&mut srv, 8, "inspect", json!({ "mode": "query", "kind": "path" }));
        let q1_arr: Vec<Value> =
            serde_json::from_str(q1["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(q1_arr.len(), 2);

        let rb = call(&mut srv, 9, "tx", json!({ "action": "rollback", "tag": "v1" }));
        assert_eq!(rb["result"]["isError"], false);

        let q2 = call(&mut srv, 10, "inspect", json!({ "mode": "query", "kind": "path" }));
        let q2_arr: Vec<Value> =
            serde_json::from_str(q2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(q2_arr.len(), 1);

        // Verify JSONL session journal was written
        let journal = std::fs::read_to_string(&log_path).unwrap();
        assert!(journal.lines().count() >= 7);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_share_encode_decode_and_import_round_trip() {
        let mut srv = McpServer::new();
        let add = call(
            &mut srv,
            1,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_node", "name": "V", "kind": "value", "params": { "value": 9.0 }, "x": 0.0, "y": 0.0, "as": "v" },
                    { "cmd": "add_node", "name": "M", "kind": "math", "params": { "op": "add", "a": 0.0, "b": 1.0 }, "x": 260.0, "y": 0.0, "as": "m" },
                    { "cmd": "connect_by_keys", "from_key": "$v", "from_socket": "value", "to_key": "$m", "to_socket": "a" }
                ]
            }),
        );
        assert_eq!(add["result"]["isError"], false, "{add}");

        let enc = call(&mut srv, 2, "inspect", json!({ "mode": "share_encode" }));
        assert_eq!(enc["result"]["isError"], false, "{enc}");
        let enc_body: Value =
            serde_json::from_str(enc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let code = enc_body["code"].as_str().unwrap().to_string();
        assert_eq!(enc_body["node_count"], 2);
        assert_eq!(enc_body["connection_count"], 1);

        let dec = call(
            &mut srv,
            3,
            "inspect",
            json!({ "mode": "share_decode", "code": format!("https://duckx.app/#{code}") }),
        );
        assert_eq!(dec["result"]["isError"], false, "{dec}");
        let dec_body: Value =
            serde_json::from_str(dec["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(dec_body["node_count"], 2);
        assert_eq!(dec_body["connection_count"], 1);

        let imp = call(
            &mut srv,
            4,
            "exec",
            json!({
                "commands": [
                    { "cmd": "import_share_code", "code": code, "x": 500.0, "y": 300.0 }
                ]
            }),
        );
        assert_eq!(imp["result"]["isError"], false, "{imp}");
        assert_eq!(srv.session.document().object_count(), 4);
        assert_eq!(srv.session.document().connection_count(), 2);
    }
}
