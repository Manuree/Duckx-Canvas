//! JSON-RPC 2.0 MCP stdio server holding an in-memory [`Session`] for live AI editing.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use duckx_core::live::{
    LiveInstanceInfo, LiveRequest, list_live_instances, resolve_live_instance,
};
use duckx_core::{
    Command, CommandResult, Document, DuckxSaveSnapshot, FsPolicy, InspectOptions, LintOptions,
    ObjectId, Payload, SaveOptions, SavedView, Session, ShareEncodeOptions, Vec2,
    collect_subtree_ids, decode_node_share_code, encode_nodes_share_code, flows_text,
    inspect_document_with_options, inspect_flows, inspect_object, inspect_object_with_options,
    inspect_subtree_with_options, lint_document, load_duckx_package, resolve_object_reference,
    save_duckx_to_path, split_duckx_reference,
};
use serde_json::{Value, json};

use crate::{CliError, schema_cmd};

/// Tool catalog and output profile for [`McpServer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpProfile {
    #[default]
    Full,
    Compact,
}

/// Startup configuration for [`McpServer`] and [`run_mcp_stdio`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct McpConfig {
    pub file: Option<PathBuf>,
    pub log: Option<PathBuf>,
    pub fs_policy: FsPolicy,
    /// Optional running desktop window target (`"auto"`, file path, filename, or instance ID).
    pub attach: Option<String>,
    pub profile: McpProfile,
    pub no_images: bool,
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

    fn ok_text(text: impl Into<String>) -> Self {
        Self {
            is_error: false,
            text: text.into(),
            images: Vec::new(),
        }
    }

    fn ok_text_with_images(text: impl Into<String>, images: Vec<InlineImage>) -> Self {
        Self {
            is_error: false,
            text: text.into(),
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
    duckx_core::encode_base64(input)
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
    loaded_app_version: Option<String>,
    live_target: Option<LiveInstanceInfo>,
    profile: McpProfile,
    #[cfg_attr(not(feature = "render"), allow(dead_code))]
    no_images: bool,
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
            loaded_app_version: None,
            live_target: None,
            profile: config.profile,
            no_images: config.no_images,
        }
    }

    #[cfg_attr(not(feature = "render"), allow(dead_code))]
    fn suppress_images(&self) -> bool {
        self.no_images || self.profile == McpProfile::Compact
    }

    pub fn from_config(config: McpConfig) -> Result<Self, CliError> {
        let initial_file = config.file.clone();
        let attach_target = config.attach.clone();
        let mut srv = Self::with_config(McpConfig {
            file: None,
            attach: None,
            ..config
        });
        if let Some(target) = attach_target {
            let inst = resolve_live_instance(Some(target.as_str())).map_err(CliError::not_found)?;
            srv.live_target = Some(inst);
        } else if let Some(path) = initial_file {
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
            "attached": self.live_target.as_ref().map(|i| i.instance_id.clone()),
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
            duckx_core::LoadedView::WorldCenter(sv) => {
                let vp = self.session.context_mut().viewport_mut();
                vp.set_pan(Vec2::new(sv.pan[0], sv.pan[1]));
                vp.set_zoom(sv.zoom);
                Some(sv)
            }
            duckx_core::LoadedView::LegacyScreenPan { pan, zoom } => {
                let vp = self.session.context_mut().viewport_mut();
                vp.set_from_legacy(Vec2::new(pan[0], pan[1]), zoom);
                None
            }
        });
        self.file_path = Some(safe_path);
        self.last_rendered_epoch = None;
        self.checkpoints.clear();
        self.last_recovery = loaded.recovery;
        self.loaded_app_version = loaded.meta.map(|m| m.app_version);
        Ok(())
    }

    fn save_to(&mut self, target: &Path, allow_recovery: bool) -> Result<PathBuf, String> {
        if !allow_recovery {
            if let Some(ver) = &self.loaded_app_version
                && crate::is_newer_app_version(ver, env!("CARGO_PKG_VERSION"))
            {
                return Err(crate::version_guard_message(target, ver));
            }
            if self.last_recovery.has_abnormalities() {
                return Err(crate::recovery_guard_message(target, &self.last_recovery));
            }
        }
        let safe_target = self.fs_policy.check_write(target)?;
        let options = SaveOptions {
            view: self.saved_view,
            selection: self.session.selection().iter().collect(),
            app_name: Some("duckx-cli-mcp".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        crate::backup_existing_file_best_effort(&safe_target);
        save_duckx_to_path(&safe_target, self.session.document(), options)
            .map_err(|e| format!("Failed to save `{}`: {e}", safe_target.display()))?;
        self.session.mark_saved();
        self.last_recovery = duckx_core::RecoveryReport::default();
        self.loaded_app_version = None;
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
                "result": { "tools": tool_definitions_for_profile(self.profile) }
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
        if let Err(msg) = validate_tool_arguments(name, args) {
            return ToolCallResult::err(msg);
        }
        match name {
            "document" => self.tool_document(args),
            "exec" => self.tool_exec(args),
            "inspect" => self.tool_inspect(args),
            "tx" => self.tool_tx(args),
            #[cfg(feature = "render")]
            "export" => self.tool_export(args),
            #[cfg(feature = "render")]
            "render_node" => self.tool_render_node(args),
            #[cfg(feature = "plugins")]
            "plugins" => self.tool_plugins(args),
            #[cfg(feature = "plugins")]
            "presets" => self.tool_presets(args),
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
                self.last_recovery = duckx_core::RecoveryReport::default();
                self.loaded_app_version = None;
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
                if let Some(inst) = &self.live_target {
                    let path = args.get("path").and_then(Value::as_str).map(String::from);
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Save { path },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
                let target = args
                    .get("path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .or_else(|| self.file_path.clone());
                let Some(target) = target else {
                    return ToolCallResult::err("No active file path; pass `path`");
                };
                let allow_recovery = args
                    .get("allow_recovery")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match self.save_to(&target, allow_recovery) {
                    Ok(saved) => ToolCallResult::ok_json(json!({
                        "ok": true,
                        "action": "save",
                        "path": saved.display().to_string(),
                        "sync": self.sync_status_json(),
                    })),
                    Err(e) => ToolCallResult::err(e),
                }
            }
            "instances" => {
                let instances: Vec<Value> = list_live_instances()
                    .into_iter()
                    .map(|info| {
                        json!({
                            "instance_id": info.instance_id,
                            "pid": info.pid,
                            "addr": info.addr,
                            "file_path": info.file_path,
                            "title": info.title,
                            "started_at_ms": info.started_at_ms,
                        })
                    })
                    .collect();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "instances": instances,
                    "attached": self.live_target.as_ref().map(|i| i.instance_id.clone()),
                }))
            }
            "attach" => {
                let target = args.get("target").and_then(Value::as_str);
                match resolve_live_instance(target) {
                    Ok(inst) => {
                        let summary = json!({
                            "ok": true,
                            "action": "attach",
                            "instance_id": inst.instance_id,
                            "pid": inst.pid,
                            "file_path": inst.file_path,
                            "title": inst.title,
                        });
                        self.live_target = Some(inst);
                        ToolCallResult::ok_json(summary)
                    }
                    Err(e) => ToolCallResult::err(e),
                }
            }
            "detach" => {
                let prev = self.live_target.take().map(|i| i.instance_id);
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "detach",
                    "detached": prev,
                    "sync": self.sync_status_json(),
                }))
            }
            other => ToolCallResult::err(format!(
                "Unknown `document` action `{other}` (expected new, open, save, instances, attach, detach)"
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
        let label = args.get("label").and_then(Value::as_str).map(String::from);
        let agent_name = args
            .get("agent_name")
            .and_then(Value::as_str)
            .map(String::from);
        let color = args.get("color").and_then(Value::as_str).map(String::from);
        let instant = args.get("instant").and_then(Value::as_bool).unwrap_or(false);
        let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
        let as_text = args
            .get("text")
            .and_then(Value::as_bool)
            .unwrap_or(self.profile == McpProfile::Compact);

        if let Some(inst) = self.live_target.clone() {
            let mut data = match crate::live_client::send_live_request(
                &inst,
                LiveRequest::Exec {
                    commands,
                    atomic,
                    label,
                    agent_name,
                    color,
                    instant,
                    strict,
                },
            ) {
                Ok(v) => v,
                Err(e) => return ToolCallResult::err(e.message),
            };
            if run_lint
                && let Ok(lint_val) = crate::live_client::send_live_request(
                    &inst,
                    LiveRequest::Inspect {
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
                        text: false,
                        width: None,
                        height: None,
                    },
                )
            {
                data["lint"] = lint_val;
            }
            if save {
                match crate::live_client::send_live_request(&inst, LiveRequest::Save { path: None })
                {
                    Ok(saved) => data["saved"] = saved,
                    Err(e) => return ToolCallResult::err(e.message),
                }
            }
            #[allow(unused_mut)]
            let mut images: Vec<InlineImage> = Vec::new();
            #[cfg(not(feature = "render"))]
            if args
                .get("preview")
                .is_some_and(|v| !v.is_null() && *v != Value::Bool(false))
            {
                return ToolCallResult::err(
                    "`preview` requires the `render` feature on `duckx-cli`",
                );
            }
            #[cfg(feature = "render")]
            if let Some(prev_cfg) = args.get("preview")
                && !prev_cfg.is_null()
                && *prev_cfg != Value::Bool(false)
            {
                if self.suppress_images() {
                    data["inline_images_suppressed"] = Value::Bool(true);
                } else {
                    let prev_obj = if prev_cfg.is_object() {
                        prev_cfg.clone()
                    } else {
                        json!({})
                    };
                    match self.live_export_args(&inst, &prev_obj, true) {
                        Ok((info, maybe_img)) => {
                            data["preview"] = info;
                            if let Some(img) = maybe_img {
                                images.push(img);
                            }
                        }
                        Err(e) => return ToolCallResult::err(e),
                    }
                }
            }
            data["attached"] = json!(inst.instance_id);
            if as_text {
                let mut text = data
                    .get("observation")
                    .and_then(Value::as_str)
                    .unwrap_or("ok")
                    .to_string();
                if let Some(crit) = data.get("critique").and_then(Value::as_str) {
                    text.push('\n');
                    text.push_str(crit);
                }
                if save
                    && let Some(p) = data
                        .get("saved")
                        .and_then(|s| s.get("path"))
                        .and_then(Value::as_str)
                {
                    text.push_str(&format!("\nsaved: {p}"));
                }
                if !images.is_empty() {
                    return ToolCallResult::ok_with_images(json!(text), images);
                }
                return ToolCallResult::ok_text(text);
            }
            return ToolCallResult::ok_with_images(data, images);
        }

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

        let before_snap = duckx_core::CanvasSnapshot::capture(self.session.document());
        let epoch_before = self.session.epoch();
        let results = if atomic || strict {
            self.session.dispatch_batch_atomic_with_policy_and_aliases(
                commands,
                Some("mcp".to_string()),
                &self.fs_policy,
            )
        } else {
            self.session
                .dispatch_batch_with_policy_and_aliases(commands, &self.fs_policy)
        };
        let (results, aliases) = match results {
            Ok(r) => r,
            Err(e) => return ToolCallResult::err(e),
        };

        #[cfg(feature = "render")]
        if sync_metrics {
            let mut measurer =
                duckx_render::CosmicTextMeasurer::new("Google Sans", crate::discover_fonts_near_cwd());
            let _ = self.session.sync_all_ascii_metrics(&mut measurer);
        }

        let lint_report = lint_document(self.session.document(), &LintOptions::default());
        let critique = lint_report.critique_text();
        if strict && let Some(crit) = critique {
            if self.session.epoch() != epoch_before {
                let _ = self.session.undo();
            }
            return ToolCallResult::err(crit);
        }

        let observation = duckx_core::observe_delta_text(
            &before_snap,
            self.session.document(),
            self.session.epoch(),
            &duckx_core::ObserveOptions::default(),
        );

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
            let allow_recovery = args
                .get("allow_recovery")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match self.save_to(&target, allow_recovery) {
                Ok(p) => Some(p.display().to_string()),
                Err(e) => return ToolCallResult::err(e),
            }
        } else {
            None
        };

        let lint_val = if run_lint {
            Some(json!({
                "ok": lint_report.ok,
                "error_count": lint_report.error_count,
                "warning_count": lint_report.warning_count,
                "summary": lint_report.summary_text(),
                "findings": lint_report.findings,
            }))
        } else {
            None
        };

        #[allow(unused_mut)]
        let mut images: Vec<InlineImage> = Vec::new();
        #[allow(unused_mut)]
        let mut preview_val: Option<Value> = None;
        #[allow(unused_mut)]
        let mut inline_images_suppressed = false;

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
            let allow_inline = !self.suppress_images();
            if !allow_inline {
                inline_images_suppressed = true;
            }
            match self.render_export_args(&prev_obj, allow_inline) {
                Ok((info, maybe_img)) => {
                    preview_val = Some(info);
                    if let Some(img) = maybe_img {
                        images.push(img);
                    }
                }
                Err(e) => return ToolCallResult::err(e),
            }
        }

        if as_text {
            let mut text = observation;
            if let Some(crit) = critique {
                text.push('\n');
                text.push_str(&crit);
            }
            if let Some(sp) = saved_path {
                text.push_str(&format!("\nsaved: {sp}"));
            }
            return ToolCallResult::ok_text_with_images(text, images);
        }

        let mut payload = json!({
            "ok": true,
            "sync": self.sync_status_json(),
            "results": results,
            "created_bounds": Value::Object(created_bounds),
            "observation": observation,
        });
        if !aliases.is_empty() {
            payload["aliases"] = Value::Object(duckx_core::batch_aliases_to_json(&aliases));
        }
        if let Some(crit) = critique {
            payload["critique"] = Value::String(crit);
        }
        if let Some(sp) = saved_path {
            payload["saved_path"] = Value::String(sp);
        }
        if let Some(lv) = lint_val {
            payload["lint"] = lv;
        }
        if let Some(pv) = preview_val {
            payload["preview"] = pv;
        }
        if inline_images_suppressed {
            payload["inline_images_suppressed"] = Value::Bool(true);
        }

        ToolCallResult::ok_with_images(payload, images)
    }

    fn resolve_mcp_selector(doc: &Document, raw: &str) -> Result<Vec<ObjectId>, String> {
        let selector = split_duckx_reference(raw).map_or(raw, |(_, sel)| sel);
        let ids = resolve_object_reference(doc, selector);
        if ids.is_empty() {
            Err(format!("No object matching reference `{raw}`"))
        } else {
            Ok(ids)
        }
    }

    fn tool_inspect(&self, args: &Value) -> ToolCallResult {
        let mode = args
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("summary");
        let include_sockets = args
            .get("sockets")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let as_text = args.get("text").and_then(Value::as_bool).unwrap_or(
            self.profile == McpProfile::Compact
                && !matches!(mode, "schema" | "sockets" | "share_encode" | "share_decode"),
        );
        let width = args
            .get("width")
            .and_then(Value::as_u64)
            .map(|v| v as usize);
        let height = args
            .get("height")
            .and_then(Value::as_u64)
            .map(|v| v as usize);
        let in_viewport = args
            .get("in_viewport")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(inst) = &self.live_target
            && matches!(
                mode,
                "context"
                    | "viewport"
                    | "clipboard"
                    | "observe"
                    | "spatial"
                    | "map"
                    | "summary"
                    | "full"
                    | "get"
                    | "query"
                    | "lint"
                    | "flows"
            )
        {
            let req = if mode == "context" && !as_text {
                LiveRequest::Context
            } else {
                let keys = args
                    .get("keys")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let in_rect = args
                    .get("in_rect")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() == 4)
                    .and_then(|a| {
                        Some([
                            a[0].as_f64()? as f32,
                            a[1].as_f64()? as f32,
                            a[2].as_f64()? as f32,
                            a[3].as_f64()? as f32,
                        ])
                    });
                LiveRequest::Inspect {
                    mode: mode.to_string(),
                    ref_selector: args.get("ref").and_then(Value::as_str).map(String::from),
                    tree: args.get("tree").and_then(Value::as_bool).unwrap_or(false),
                    keys,
                    kind: args.get("kind").and_then(Value::as_str).map(String::from),
                    name: args.get("name").and_then(Value::as_str).map(String::from),
                    parent: args.get("parent").and_then(Value::as_str).map(String::from),
                    in_rect,
                    in_viewport,
                    full: mode == "full"
                        || args.get("full").and_then(Value::as_bool).unwrap_or(false),
                    sockets: include_sockets,
                    text: as_text || matches!(mode, "observe" | "map"),
                    width,
                    height,
                }
            };
            return match crate::live_client::send_live_request(inst, req) {
                Ok(val) => {
                    if (matches!(mode, "observe" | "map") || (as_text && mode != "flows"))
                        && let Some(t) = val.get("text").and_then(Value::as_str)
                    {
                        ToolCallResult::ok_text(t)
                    } else {
                        ToolCallResult::ok_json(val)
                    }
                }
                Err(e) => ToolCallResult::err(e.message),
            };
        }

        let vp_rect = in_viewport.then(|| self.session.context().viewport().world_bounds());
        match mode {
            "viewport" => {
                let doc = self.session.document();
                let vp = self.session.context().viewport();
                if as_text {
                    ToolCallResult::ok_text(duckx_core::format_viewport_text(doc, &vp))
                } else {
                    ToolCallResult::ok_json(duckx_core::inspect_viewport_json(doc, &vp, true))
                }
            }
            "context" => {
                let doc = self.session.document();
                let vp = self.session.context().viewport();
                let wb = vp.world_bounds();
                let center = vp.pan();
                let visible_count = doc.query_viewport(wb).len();
                if as_text {
                    return ToolCallResult::ok_text(format!(
                        "headless epoch={} dirty={} objects={} visible={} connections={} viewport=[{:.0},{:.0}]..[{:.0},{:.0}] center=[{:.0},{:.0}] zoom={:.2}",
                        self.session.epoch(),
                        self.session.is_dirty(),
                        doc.object_count(),
                        visible_count,
                        doc.connection_count(),
                        wb.min.x,
                        wb.min.y,
                        wb.max.x,
                        wb.max.y,
                        center.x,
                        center.y,
                        vp.zoom(),
                    ));
                }
                ToolCallResult::ok_json(json!({
                    "mode": "headless",
                    "attached": null,
                    "sync": self.sync_status_json(),
                    "objects": doc.object_count(),
                    "visible_object_count": visible_count,
                    "connections": doc.connection_count(),
                    "viewport": {
                        "center": [center.x, center.y],
                        "zoom": vp.zoom(),
                        "screen_size": [vp.screen_size().x, vp.screen_size().y],
                        "world_bounds": [wb.min.x, wb.min.y, wb.max.x, wb.max.y],
                    },
                }))
            }
            "observe" => {
                let doc = self.session.document();
                let obs_opts = duckx_core::ObserveOptions::default();
                if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    ToolCallResult::ok_text(duckx_core::observe_subtree_text(doc, &roots, &obs_opts))
                } else if let Some(keys) = args.get("keys").and_then(Value::as_array) {
                    let mut ids = Vec::new();
                    for k_val in keys {
                        let Some(k) = k_val.as_str() else {
                            return ToolCallResult::err("`keys` entries must be strings");
                        };
                        match Self::resolve_mcp_selector(doc, k) {
                            Ok(matched) => ids.extend(matched),
                            Err(e) => return ToolCallResult::err(e),
                        }
                    }
                    if args.get("tree").and_then(Value::as_bool).unwrap_or(false) {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    ToolCallResult::ok_text(duckx_core::observe_ids_text(doc, &ids, &obs_opts))
                } else if let Some(v) = args.get("in_rect").filter(|v| !v.is_null()) {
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
                    let rect = duckx_core::Aabb {
                        min: Vec2::new(x as f32, y as f32),
                        max: Vec2::new((x + w.max(0.0)) as f32, (y + h.max(0.0)) as f32),
                    };
                    let ids = doc.query_viewport(rect);
                    ToolCallResult::ok_text(duckx_core::observe_ids_text(doc, &ids, &obs_opts))
                } else if let Some(rect) = vp_rect {
                    let ids = doc.query_viewport(rect);
                    ToolCallResult::ok_text(duckx_core::observe_ids_text(doc, &ids, &obs_opts))
                } else {
                    ToolCallResult::ok_text(duckx_core::observe_document_text(doc, &obs_opts))
                }
            }
            "spatial" => {
                let doc = self.session.document();
                let sp_opts = duckx_core::SpatialOptions::default();
                let report = if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    let ids = collect_subtree_ids(doc, &roots);
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else if let Some(keys) = args.get("keys").and_then(Value::as_array) {
                    let mut ids = Vec::new();
                    for k_val in keys {
                        let Some(k) = k_val.as_str() else {
                            return ToolCallResult::err("`keys` entries must be strings");
                        };
                        match Self::resolve_mcp_selector(doc, k) {
                            Ok(matched) => ids.extend(matched),
                            Err(e) => return ToolCallResult::err(e),
                        }
                    }
                    if args.get("tree").and_then(Value::as_bool).unwrap_or(false) {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else if let Some(v) = args.get("in_rect").filter(|v| !v.is_null()) {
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
                    let rect = duckx_core::Aabb {
                        min: Vec2::new(x as f32, y as f32),
                        max: Vec2::new((x + w.max(0.0)) as f32, (y + h.max(0.0)) as f32),
                    };
                    let ids = doc.query_viewport(rect);
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else if let Some(rect) = vp_rect {
                    let ids = doc.query_viewport(rect);
                    duckx_core::analyze_spatial_ids(doc, &ids, &sp_opts)
                } else {
                    duckx_core::analyze_spatial(doc, &sp_opts)
                };
                if as_text {
                    ToolCallResult::ok_text(report.to_text())
                } else {
                    match serde_json::to_value(report) {
                        Ok(v) => ToolCallResult::ok_json(v),
                        Err(e) => ToolCallResult::err(e.to_string()),
                    }
                }
            }
            "map" => {
                let doc = self.session.document();
                let mut map_opts = duckx_core::MapOptions::default();
                if let Some(w) = width {
                    map_opts.width = w;
                }
                if let Some(h) = height {
                    map_opts.height = h;
                }
                if let Some(v) = args.get("in_rect").filter(|v| !v.is_null()) {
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
                    map_opts.frame_rect = Some(duckx_core::Aabb {
                        min: Vec2::new(x as f32, y as f32),
                        max: Vec2::new((x + w.max(0.0)) as f32, (y + h.max(0.0)) as f32),
                    });
                } else if let Some(rect) = vp_rect {
                    map_opts.frame_rect = Some(rect);
                }
                let text = if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    let ids = collect_subtree_ids(doc, &roots);
                    duckx_core::render_ascii_map_ids(doc, &ids, &map_opts)
                } else if let Some(keys) = args.get("keys").and_then(Value::as_array) {
                    let mut ids = Vec::new();
                    for k_val in keys {
                        let Some(k) = k_val.as_str() else {
                            return ToolCallResult::err("`keys` entries must be strings");
                        };
                        match Self::resolve_mcp_selector(doc, k) {
                            Ok(matched) => ids.extend(matched),
                            Err(e) => return ToolCallResult::err(e),
                        }
                    }
                    if args.get("tree").and_then(Value::as_bool).unwrap_or(false) {
                        ids = collect_subtree_ids(doc, &ids);
                    }
                    duckx_core::render_ascii_map_ids(doc, &ids, &map_opts)
                } else {
                    duckx_core::render_ascii_map(doc, &map_opts)
                };
                ToolCallResult::ok_text(text)
            }
            "summary" | "full" => {
                if as_text {
                    let doc = self.session.document();
                    let obs_opts = duckx_core::ObserveOptions::default();
                    let text = if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                        let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                            Ok(ids) => ids,
                            Err(e) => return ToolCallResult::err(e),
                        };
                        duckx_core::observe_subtree_text(doc, &roots, &obs_opts)
                    } else {
                        duckx_core::observe_document_text(doc, &obs_opts)
                    };
                    return ToolCallResult::ok_text(text);
                }
                let full = mode == "full"
                    || args.get("full").and_then(Value::as_bool).unwrap_or(false);
                let opts = InspectOptions {
                    include_data: full,
                    include_sockets,
                };
                let doc = self.session.document();
                let report = if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    inspect_subtree_with_options(doc, &roots, opts)
                } else {
                    inspect_document_with_options(doc, opts)
                };
                let mut val = match serde_json::to_value(report) {
                    Ok(v) => v,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                val["sync"] = self.sync_status_json();
                ToolCallResult::ok_json(val)
            }
            "get" => {
                let doc = self.session.document();
                let mut raw_selectors: Vec<String> = Vec::new();
                if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    raw_selectors.push(ref_str.to_string());
                }
                if let Some(keys) = args.get("keys").and_then(Value::as_array) {
                    for k_val in keys {
                        let Some(k) = k_val.as_str() else {
                            return ToolCallResult::err("`keys` entries must be strings");
                        };
                        raw_selectors.push(k.to_string());
                    }
                }
                if raw_selectors.is_empty() {
                    return ToolCallResult::err("Missing `keys` or `ref` for `inspect.get`");
                }
                let mut seen = std::collections::HashSet::new();
                let mut target_ids = Vec::new();
                for sel in &raw_selectors {
                    let matched = match Self::resolve_mcp_selector(doc, sel) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    for id in matched {
                        if seen.insert(id) {
                            target_ids.push(id);
                        }
                    }
                }
                if args.get("tree").and_then(Value::as_bool).unwrap_or(false) {
                    target_ids = collect_subtree_ids(doc, &target_ids);
                }
                if as_text {
                    return ToolCallResult::ok_text(duckx_core::observe_ids_text(
                        doc,
                        &target_ids,
                        &duckx_core::ObserveOptions::default(),
                    ));
                }
                let opts = InspectOptions {
                    include_data: true,
                    include_sockets,
                };
                let out: Vec<_> = target_ids
                    .into_iter()
                    .filter_map(|id| inspect_object_with_options(doc, id, opts))
                    .collect();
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
                    _ => vp_rect,
                };
                let candidates = match rect {
                    Some(r) => doc.query_viewport(r),
                    None => doc.stack_order(),
                };
                let opts = InspectOptions {
                    include_data: full,
                    include_sockets,
                };
                let mut matched = Vec::new();
                let mut matched_ids = Vec::new();
                for id in candidates {
                    let Some(item) = inspect_object_with_options(doc, id, opts) else {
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
                    matched_ids.push(id);
                    matched.push(item);
                }
                if as_text {
                    return ToolCallResult::ok_text(duckx_core::observe_ids_text(
                        doc,
                        &matched_ids,
                        &duckx_core::ObserveOptions::default(),
                    ));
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
                if as_text {
                    return ToolCallResult::ok_text(report.summary_text());
                }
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
                if let Some(cmd) = args.get("cmd").and_then(Value::as_str) {
                    cli_args.push("--cmd".to_string());
                    cli_args.push(cmd.to_string());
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
                if let Some(kind) = args.get("kind").and_then(Value::as_str) {
                    return match schema_cmd::cmd_sockets(&[
                        "--kind".to_string(),
                        kind.to_string(),
                        "--json".to_string(),
                    ])
                    .map_err(|e| e.message)
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string()))
                    {
                        Ok(v) => ToolCallResult::ok_json(v),
                        Err(e) => ToolCallResult::err(e),
                    };
                }
                let ref_sel = args.get("ref").and_then(Value::as_str);
                let name = args.get("name").and_then(Value::as_str);
                let keys: Vec<String> = args
                    .get("keys")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if ref_sel.is_none() && name.is_none() && keys.is_empty() {
                    return ToolCallResult::err(
                        "Provide `kind`, `ref`, `name`, or `keys` for `inspect.sockets`",
                    );
                }
                if let Some(inst) = self.live_target.clone() {
                    return match crate::live_client::send_live_request(
                        &inst,
                        LiveRequest::Inspect {
                            mode: "sockets".to_string(),
                            ref_selector: ref_sel.map(str::to_string),
                            tree: false,
                            keys,
                            kind: None,
                            name: name.map(str::to_string),
                            parent: None,
                            in_rect: None,
                            in_viewport: false,
                            full: false,
                            sockets: true,
                            text: false,
                            width: None,
                            height: None,
                        },
                    ) {
                        Ok(v) => ToolCallResult::ok_json(v),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
                let doc = self.session.document();
                let target_id = if let Some(sel) = ref_sel {
                    duckx_core::resolve_object_reference(doc, sel)
                        .into_iter()
                        .next()
                } else if let Some(k) = keys.first() {
                    doc.object_by_key(k)
                } else if let Some(n) = name {
                    doc.objects_by_name(n).into_iter().next()
                } else {
                    None
                };
                let Some(id) = target_id else {
                    return ToolCallResult::err("No matching object found");
                };
                let Some(info) = duckx_core::inspect_object(doc, id, false) else {
                    return ToolCallResult::err("Object payload missing");
                };
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "key": info.key,
                    "name": info.name,
                    "kind": info.kind,
                    "sockets": info.sockets,
                }))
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
                let doc = self.session.document();
                let flows = if let Some(ref_str) = args.get("ref").and_then(Value::as_str) {
                    let roots = match Self::resolve_mcp_selector(doc, ref_str) {
                        Ok(ids) => ids,
                        Err(e) => return ToolCallResult::err(e),
                    };
                    crate::filter_flows_for_subtree(doc, &roots)
                } else {
                    inspect_flows(doc)
                };
                if args.get("text").and_then(Value::as_bool).unwrap_or(false) {
                    return ToolCallResult::ok_json(json!({ "text": flows_text(&flows) }));
                }
                match serde_json::to_value(flows) {
                    Ok(v) => ToolCallResult::ok_json(json!({ "flows": v })),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "clipboard" => {
                let include_b64 = args.get("full").and_then(Value::as_bool).unwrap_or(false);
                ToolCallResult::ok_json(duckx_core::inspect_clipboard_json(
                    self.session.clipboard(),
                    include_b64,
                ))
            }
            other => ToolCallResult::err(format!(
                "Unknown inspect mode `{other}` (expected observe, spatial, map, summary, full, context, viewport, get, query, lint, schema, sockets, flows, clipboard, share_encode, share_decode)"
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
                if let Some(inst) = &self.live_target {
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Tx {
                            action: "undo".to_string(),
                            tag: None,
                        },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
                let changed = self.session.undo();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "undo",
                    "changed": changed,
                    "sync": self.sync_status_json(),
                }))
            }
            "redo" => {
                if let Some(inst) = &self.live_target {
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Tx {
                            action: "redo".to_string(),
                            tag: None,
                        },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
                let changed = self.session.redo();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "action": "redo",
                    "changed": changed,
                    "sync": self.sync_status_json(),
                }))
            }
            "checkpoint" => {
                if let Some(inst) = &self.live_target {
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Tx {
                            action: "checkpoint".to_string(),
                            tag: Some(tag.to_string()),
                        },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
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
                if let Some(inst) = &self.live_target {
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Tx {
                            action: "rollback".to_string(),
                            tag: Some(tag.to_string()),
                        },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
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
                if let Some(inst) = &self.live_target {
                    return match crate::live_client::send_live_request(
                        inst,
                        LiveRequest::Tx {
                            action: "list_checkpoints".to_string(),
                            tag: None,
                        },
                    ) {
                        Ok(data) => ToolCallResult::ok_json(data),
                        Err(e) => ToolCallResult::err(e.message),
                    };
                }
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
        let ref_sel = args.get("ref").and_then(Value::as_str);
        let frame_sel = args
            .get("container")
            .or_else(|| args.get("frame"))
            .and_then(Value::as_str);
        let keys = args.get("keys").and_then(Value::as_array);
        let selector_count =
            usize::from(ref_sel.is_some()) + usize::from(frame_sel.is_some()) + usize::from(keys.is_some());
        if selector_count > 1 {
            return Err("`ref`, `frame`, and `keys` are mutually exclusive".to_string());
        }
        if let Some(ref_str) = ref_sel {
            target_ids.extend(Self::resolve_mcp_selector(self.session.document(), ref_str)?);
        } else if let Some(frame_sel) = frame_sel {
            let fid = crate::resolve_frame_selector(self.session.document(), frame_sel)
                .map_err(|e| e.message)?;
            target_ids.push(fid);
        } else if let Some(keys) = keys {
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
            let fmt = crate::export_format_from_path(&safe).map_err(|e| e.message)?;
            validated.push((p.clone(), safe, fmt));
        }

        let mut written = Vec::with_capacity(validated.len());
        let mut first_image: Option<InlineImage> = None;
        for (raw, safe, fmt) in validated {
            if let Some(parent) = safe.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            match fmt {
                crate::ExportFormat::Svg => {
                    let output = duckx_render::export_document_objects_to_svg(
                        self.session.document(),
                        &target_ids,
                        padding,
                        background,
                    )?;
                    let byte_len = output.svg.len();
                    std::fs::write(&safe, output.svg.as_bytes()).map_err(|e| e.to_string())?;
                    if inline_image
                        && first_image.is_none()
                        && let Ok(tree) = duckx_render::parse_svg_tree(output.svg.as_bytes())
                        && let Some((w, h, bgra)) = duckx_render::rasterize_svg_bgra(
                            &tree,
                            output.width,
                            output.height,
                            0.0,
                            None,
                            1024,
                        )
                    {
                        let mut rgba = bgra;
                        for px in rgba.as_chunks_mut::<4>().0 {
                            px.swap(0, 2);
                        }
                        let decoded = duckx_render::DecodedImage::new_rgba(
                            w,
                            h,
                            std::sync::Arc::from(rgba),
                        );
                        if let Ok(png) = duckx_render::encode_png(&decoded) {
                            first_image = Some(("image/png".to_string(), png));
                        }
                    }
                    written.push(json!({
                        "width": output.width.round().max(1.0) as u32,
                        "height": output.height.round().max(1.0) as u32,
                        "bytes": byte_len,
                        "out": raw,
                    }));
                }
                crate::ExportFormat::Raster(raster_fmt) => {
                    let opts = duckx_render::DocumentRasterOptions {
                        format: raster_fmt,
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
                    std::fs::write(&safe, &output.encoded_bytes).map_err(|e| e.to_string())?;
                    if inline_image && first_image.is_none() {
                        if matches!(
                            raster_fmt,
                            duckx_render::RasterFormat::Png
                                | duckx_render::RasterFormat::Jpeg
                                | duckx_render::RasterFormat::WebP
                        ) {
                            first_image = Some((
                                mime_for_format(raster_fmt).to_string(),
                                output.encoded_bytes.clone(),
                            ));
                        } else if let Ok(decoded) =
                            duckx_render::decode_image_bytes(&output.encoded_bytes)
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
            }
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
    fn live_export_args(
        &mut self,
        inst: &LiveInstanceInfo,
        args: &Value,
        default_inline: bool,
    ) -> Result<(Value, Option<InlineImage>), String> {
        let ref_selector = args.get("ref").and_then(Value::as_str).map(String::from);
        let frame_selector = args
            .get("container")
            .or_else(|| args.get("frame"))
            .and_then(Value::as_str)
            .map(String::from);
        let keys: Vec<String> = args
            .get("keys")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if frame_selector.is_some() && !keys.is_empty() {
            return Err("`frame` and `keys` are mutually exclusive".to_string());
        }
        if ref_selector.is_some() && (frame_selector.is_some() || !keys.is_empty()) {
            return Err("`ref` cannot be combined with `frame` or `keys`".to_string());
        }
        let scale = args
            .get("scale")
            .and_then(Value::as_f64)
            .map(|v| v as f32);
        if let Some(s) = scale
            && (!s.is_finite() || s <= 0.0)
        {
            return Err("`scale` must be finite and > 0".to_string());
        }
        let padding = args
            .get("padding")
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .unwrap_or(0.0);
        if !padding.is_finite() || padding < 0.0 {
            return Err("`padding` must be finite and >= 0".to_string());
        }
        let background = match args.get("bg").and_then(Value::as_str) {
            Some(s) => crate::parse_hex_color(s)
                .map_err(|e| e.message)?
                .map(|c| [c.r, c.g, c.b, c.a]),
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
            for item in arr {
                if let Some(s) = item.as_str() {
                    out_paths.push(s.to_string());
                }
            }
        }
        if out_paths.is_empty() && !inline_image {
            return Err("Specify `out` / `paths` or keep `inline_image: true`".to_string());
        }

        if out_paths.is_empty() {
            let resp = crate::live_client::send_live_request(
                inst,
                LiveRequest::Export {
                    ref_selector,
                    frame: frame_selector,
                    keys,
                    format: Some("png".to_string()),
                    scale,
                    padding,
                    background,
                },
            )
            .map_err(|e| e.message)?;
            let b64 = resp
                .get("data_base64")
                .and_then(Value::as_str)
                .ok_or_else(|| "Live export response missing `data_base64`".to_string())?;
            let bytes = duckx_core::decode_base64(b64)?;
            let width = resp.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = resp.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
            let info = json!({
                "ok": true,
                "width": width,
                "height": height,
                "bytes": bytes.len(),
                "inline": true,
            });
            return Ok((info, Some(("image/png".to_string(), bytes))));
        }

        let mut validated = Vec::with_capacity(out_paths.len());
        for p in &out_paths {
            let safe = self.fs_policy.check_write(Path::new(p))?;
            let fmt = crate::export_format_from_path(&safe).map_err(|e| e.message)?;
            validated.push((p.clone(), safe, fmt));
        }

        let mut written = Vec::with_capacity(validated.len());
        let mut first_image: Option<InlineImage> = None;
        for (raw, safe, fmt) in validated {
            let resp = crate::live_client::send_live_request(
                inst,
                LiveRequest::Export {
                    ref_selector: ref_selector.clone(),
                    frame: frame_selector.clone(),
                    keys: keys.clone(),
                    format: Some(fmt.as_live_str().to_string()),
                    scale,
                    padding,
                    background,
                },
            )
            .map_err(|e| e.message)?;
            let b64 = resp
                .get("data_base64")
                .and_then(Value::as_str)
                .ok_or_else(|| "Live export response missing `data_base64`".to_string())?;
            let bytes = duckx_core::decode_base64(b64)?;
            if let Some(parent) = safe.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&safe, &bytes).map_err(|e| e.to_string())?;
            let width = resp.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = resp.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
            if inline_image && first_image.is_none() {
                match fmt {
                    crate::ExportFormat::Svg => {
                        if let Ok(tree) = duckx_render::parse_svg_tree(&bytes)
                            && let Some((w, h, bgra)) = duckx_render::rasterize_svg_bgra(
                                &tree,
                                width.max(1) as f32,
                                height.max(1) as f32,
                                0.0,
                                None,
                                1024,
                            )
                        {
                            let mut rgba = bgra;
                            for px in rgba.as_chunks_mut::<4>().0 {
                                px.swap(0, 2);
                            }
                            let decoded = duckx_render::DecodedImage::new_rgba(
                                w,
                                h,
                                std::sync::Arc::from(rgba),
                            );
                            if let Ok(png) = duckx_render::encode_png(&decoded) {
                                first_image = Some(("image/png".to_string(), png));
                            }
                        }
                    }
                    crate::ExportFormat::Raster(raster_fmt) => {
                        if matches!(
                            raster_fmt,
                            duckx_render::RasterFormat::Png
                                | duckx_render::RasterFormat::Jpeg
                                | duckx_render::RasterFormat::WebP
                        ) {
                            first_image = Some((mime_for_format(raster_fmt).to_string(), bytes.clone()));
                        } else if let Ok(decoded) = duckx_render::decode_image_bytes(&bytes)
                            && let Ok(png) = duckx_render::encode_png(&decoded)
                        {
                            first_image = Some(("image/png".to_string(), png));
                        }
                    }
                }
            }
            written.push(json!({
                "width": width,
                "height": height,
                "bytes": bytes.len(),
                "out": raw,
            }));
        }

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
        let mut effective_args = args.clone();
        if self.suppress_images()
            && let Some(map) = effective_args.as_object_mut()
        {
            map.insert("inline_image".to_string(), Value::Bool(false));
        }
        if let Some(inst) = self.live_target.clone() {
            return match self.live_export_args(&inst, &effective_args, !self.suppress_images()) {
                Ok((mut info, maybe_img)) => {
                    info["attached"] = json!(inst.instance_id);
                    if self.suppress_images() {
                        info["inline_images_suppressed"] = Value::Bool(true);
                    }
                    let images = maybe_img.into_iter().collect();
                    ToolCallResult::ok_with_images(info, images)
                }
                Err(e) => ToolCallResult::err(e),
            };
        }
        match self.render_export_args(&effective_args, !self.suppress_images()) {
            Ok((mut info, maybe_img)) => {
                info["sync"] = self.sync_status_json();
                if self.suppress_images() {
                    info["inline_images_suppressed"] = Value::Bool(true);
                }
                let images = maybe_img.into_iter().collect();
                ToolCallResult::ok_with_images(info, images)
            }
            Err(e) => ToolCallResult::err(e),
        }
    }

    #[cfg(feature = "plugins")]
    fn tool_plugins(&mut self, args: &Value) -> ToolCallResult {
        use duckx_core::AppPaths;
        use duckx_services::plugins::{
            PluginConfig, PythonWorker, detect_python, discover_plugins, remove_plugin,
        };

        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list");
        let paths = AppPaths::resolve();
        let plugins_dir = match args.get("plugins_dir").and_then(Value::as_str) {
            Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                Ok(safe) => safe,
                Err(e) => return ToolCallResult::err(e),
            },
            None => paths.plugins_dir(),
        };
        let config_path = paths.plugins_config_path();
        let models_dir = match args.get("models_dir").and_then(Value::as_str) {
            Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                Ok(safe) => safe,
                Err(e) => return ToolCallResult::err(e),
            },
            None => paths.models_dir(),
        };

        match action {
            "list" => {
                let cfg = PluginConfig::load_from(&config_path);
                let plugins = discover_plugins(&plugins_dir, &cfg);
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "plugins_dir": plugins_dir.display().to_string(),
                    "count": plugins.len(),
                    "plugins": plugins,
                }))
            }
            "enable" | "disable" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for plugins enable/disable");
                };
                let enabled = action == "enable";
                let mut cfg = PluginConfig::load_from(&config_path);
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let Some(found) = plugins.iter().find(|p| p.manifest.id.eq_ignore_ascii_case(id))
                else {
                    return ToolCallResult::err(format!("Installed plugin `{id}` not found"));
                };
                let canonical = found.manifest.id.clone();
                cfg.set_enabled(&canonical, enabled);
                if let Err(e) = cfg.save_to(&config_path) {
                    return ToolCallResult::err(e.to_string());
                }
                ToolCallResult::ok_json(json!({ "ok": true, "id": canonical, "enabled": enabled }))
            }
            "remove" | "uninstall" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for plugins remove");
                };
                let mut cfg = PluginConfig::load_from(&config_path);
                if let Err(e) = remove_plugin(id, &plugins_dir, &mut cfg) {
                    return ToolCallResult::err(e.to_string());
                }
                if let Err(e) = cfg.save_to(&config_path) {
                    return ToolCallResult::err(e.to_string());
                }
                ToolCallResult::ok_json(json!({ "ok": true, "removed": id }))
            }
            "check" => {
                let cfg = PluginConfig::load_from(&config_path);
                let interp = match detect_python(cfg.python_path.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let runtime_dir = paths.python_runtime_dir();
                let mut worker = match PythonWorker::start_with_dirs(
                    &interp,
                    &runtime_dir,
                    &models_dir,
                    cfg.max_loaded_models,
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let sync = worker.sync_plugins(
                    &plugins,
                    &models_dir,
                    &BTreeMap::new(),
                    cfg.max_loaded_models,
                );
                worker.shutdown();
                match sync {
                    Ok(s) => ToolCallResult::ok_json(json!({
                        "ok": true,
                        "python": interp,
                        "sync": s,
                    })),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            "dispatch_events" => {
                use duckx_services::plugins::EventHookDispatcher;
                self.session.set_event_recording(true);
                let raw_events = self.session.drain_events();
                let doc = self.session.document();
                let dtos: Vec<duckx_core::SessionEventDto> =
                    raw_events.iter().map(|e| e.to_dto(doc)).collect();
                let cfg = PluginConfig::load_from(&config_path);
                let interp = match detect_python(cfg.python_path.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let runtime_dir = paths.python_runtime_dir();
                let mut worker = match PythonWorker::start_with_dirs(
                    &interp,
                    &runtime_dir,
                    &models_dir,
                    cfg.max_loaded_models,
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let sync = match worker.sync_plugins(
                    &plugins,
                    &models_dir,
                    &BTreeMap::new(),
                    cfg.max_loaded_models,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        worker.shutdown();
                        return ToolCallResult::err(e.to_string());
                    }
                };
                let mut disp = EventHookDispatcher::new();
                disp.set_hooks(sync.event_hooks);
                disp.push_events(&dtos, std::time::Instant::now());
                let batches = disp.flush_all();
                let mut applied = 0usize;
                let mut hook_reports = Vec::new();
                for batch in batches {
                    let snapshot = duckx_core::build_session_snapshot(&self.session, true);
                    match worker.execute_event_hook(
                        &batch.hook_id,
                        &batch.events,
                        snapshot,
                        None,
                        |_| {},
                    ) {
                        Ok(res) => {
                            let mut cmd_count = 0usize;
                            if !res.commands.is_empty() {
                                let cmds: Result<Vec<Command>, _> = res
                                    .commands
                                    .iter()
                                    .map(|c| serde_json::from_value(c.clone()))
                                    .collect();
                                if let Ok(cmds) = cmds
                                    && self
                                        .session
                                        .dispatch_batch_atomic_with_policy(
                                            cmds,
                                            Some(format!("Hook: {}", batch.hook_id)),
                                            &self.fs_policy,
                                        )
                                        .is_ok()
                                {
                                    cmd_count = res.commands.len();
                                    applied += cmd_count;
                                    let _ = self.session.drain_events();
                                }
                            }
                            hook_reports.push(json!({
                                "hook_id": batch.hook_id,
                                "events": batch.events.len(),
                                "applied_commands": cmd_count,
                                "outputs": res.outputs,
                            }));
                        }
                        Err(e) => hook_reports.push(json!({
                            "hook_id": batch.hook_id,
                            "error": e.to_string(),
                        })),
                    }
                }
                worker.shutdown();
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "dispatched_events": dtos.len(),
                    "applied_commands": applied,
                    "hooks": hook_reports,
                    "sync": self.sync_status_json(),
                }))
            }
            "import" => {
                use duckx_services::plugins::{find_importer_for_path, run_importer_direct};
                let Some(file_str) = args.get("file").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `file` for plugins import");
                };
                let safe_in = match self.fs_policy.check_read(Path::new(file_str)) {
                    Ok(p) => p,
                    Err(e) => return ToolCallResult::err(e),
                };
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                let cfg = PluginConfig::load_from(&config_path);
                let interp = match detect_python(cfg.python_path.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let runtime_dir = paths.python_runtime_dir();
                let mut worker = match PythonWorker::start_with_dirs(
                    &interp,
                    &runtime_dir,
                    &models_dir,
                    cfg.max_loaded_models,
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let sync = match worker.sync_plugins(
                    &plugins,
                    &models_dir,
                    &BTreeMap::new(),
                    cfg.max_loaded_models,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        worker.shutdown();
                        return ToolCallResult::err(e.to_string());
                    }
                };
                let importer_id = match args.get("importer").and_then(Value::as_str) {
                    Some(id) => id.to_string(),
                    None => match find_importer_for_path(&sync.importers, &safe_in) {
                        Some(imp) => imp.id.clone(),
                        None => {
                            worker.shutdown();
                            return ToolCallResult::err(format!(
                                "No enabled add-on importer matches `{}`",
                                safe_in.display()
                            ));
                        }
                    },
                };
                let snap = duckx_core::build_session_snapshot(&self.session, true);
                let imp_res = run_importer_direct(
                    &worker,
                    &importer_id,
                    &safe_in,
                    snap,
                    params,
                    None,
                    |_| {},
                );
                worker.shutdown();
                let imp = match imp_res {
                    Ok(r) => r,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let mut commands = Vec::with_capacity(imp.commands.len());
                for (idx, raw) in imp.commands.iter().enumerate() {
                    match serde_json::from_value::<Command>(raw.clone()) {
                        Ok(cmd) => commands.push(cmd),
                        Err(e) => {
                            return ToolCallResult::err(format!(
                                "Invalid command #{idx} from importer `{importer_id}`: {e}"
                            ));
                        }
                    }
                }
                let command_results = if commands.is_empty() {
                    Vec::new()
                } else {
                    match self.session.dispatch_batch_atomic_with_policy(
                        commands,
                        Some(format!("Import: {}", safe_in.display())),
                        &self.fs_policy,
                    ) {
                        Ok(res) => res,
                        Err(e) => return ToolCallResult::err(e),
                    }
                };
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "importer": importer_id,
                    "file": safe_in.display().to_string(),
                    "applied_commands": command_results.len(),
                    "outputs": imp.outputs,
                    "sync": self.sync_status_json(),
                }))
            }
            "run_script" => {
                let Some(script_id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for plugins run_script");
                };
                let full = args.get("full").and_then(Value::as_bool).unwrap_or(true);
                let inputs = args.get("inputs").cloned().unwrap_or_else(|| json!({}));
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                let snapshot = duckx_core::build_session_snapshot(&self.session, full);

                let cfg = PluginConfig::load_from(&config_path);
                let interp = match detect_python(cfg.python_path.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let runtime_dir = paths.python_runtime_dir();
                let mut worker = match PythonWorker::start_with_dirs(
                    &interp,
                    &runtime_dir,
                    &models_dir,
                    cfg.max_loaded_models,
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                if let Err(e) = worker.sync_plugins(
                    &plugins,
                    &models_dir,
                    &BTreeMap::new(),
                    cfg.max_loaded_models,
                ) {
                    worker.shutdown();
                    return ToolCallResult::err(e.to_string());
                }
                let exec_res = worker.execute_script(
                    script_id,
                    snapshot,
                    inputs,
                    params,
                    None,
                    |_| {},
                );
                worker.shutdown();
                let script_out = match exec_res {
                    Ok(out) => out,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let mut commands = Vec::with_capacity(script_out.commands.len());
                for (idx, raw) in script_out.commands.iter().enumerate() {
                    match serde_json::from_value::<Command>(raw.clone()) {
                        Ok(cmd) => commands.push(cmd),
                        Err(e) => {
                            return ToolCallResult::err(format!(
                                "Invalid command #{idx} from script `{script_id}`: {e}"
                            ));
                        }
                    }
                }
                let command_results = if commands.is_empty() {
                    Vec::new()
                } else {
                    match self.session.dispatch_batch_atomic_with_policy(
                        commands,
                        Some(format!("Script: {script_id}")),
                        &self.fs_policy,
                    ) {
                        Ok(res) => res,
                        Err(e) => return ToolCallResult::err(e),
                    }
                };
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "id": script_id,
                    "outputs": script_out.outputs,
                    "applied_commands": command_results.len(),
                    "command_results": command_results,
                    "sync": self.sync_status_json(),
                }))
            }
            "run" => {
                let Some(target_id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for plugins run");
                };
                let target_kind = args
                    .get("target_kind")
                    .and_then(Value::as_str)
                    .unwrap_or("node");
                let inputs = args.get("inputs").cloned().unwrap_or_else(|| json!({}));
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));

                let cfg = PluginConfig::load_from(&config_path);
                let interp = match detect_python(cfg.python_path.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let plugins = discover_plugins(&plugins_dir, &cfg);
                let runtime_dir = paths.python_runtime_dir();
                let mut worker = match PythonWorker::start_with_dirs(
                    &interp,
                    &runtime_dir,
                    &models_dir,
                    cfg.max_loaded_models,
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                if let Err(e) = worker.sync_plugins(
                    &plugins,
                    &models_dir,
                    &BTreeMap::new(),
                    cfg.max_loaded_models,
                ) {
                    worker.shutdown();
                    return ToolCallResult::err(e.to_string());
                }
                let res = match target_kind {
                    "script" => worker
                        .execute_script(
                            target_id,
                            duckx_core::build_session_snapshot(&self.session, true),
                            inputs,
                            params,
                            None,
                            |_| {},
                        )
                        .map(|r| json!({ "outputs": r.outputs, "commands": r.commands })),
                    "ui_event" => worker
                        .execute_with_doc(
                            "ui_event",
                            target_id,
                            json!({ "event": inputs }),
                            params,
                            Some(duckx_core::build_session_snapshot(&self.session, true)),
                            None,
                            |_| {},
                        )
                        .map(|r| json!({ "outputs": r.outputs, "commands": r.commands })),
                    "object" => worker.execute_object(target_id, inputs, params, None, |_| {}),
                    "tool" => worker.execute_tool(target_id, inputs, params, None, |_| {}),
                    _ => worker.execute_node(target_id, inputs, params, None, |_| {}),
                };
                worker.shutdown();
                match res {
                    Ok(outputs) => ToolCallResult::ok_json(json!({
                        "ok": true,
                        "id": target_id,
                        "target_kind": target_kind,
                        "outputs": outputs,
                    })),
                    Err(e) => ToolCallResult::err(e.to_string()),
                }
            }
            other => ToolCallResult::err(format!(
                "Unknown `plugins` action `{other}` (expected list, enable, disable, remove, check, run, or run_script)"
            )),
        }
    }

    #[cfg(feature = "plugins")]
    fn tool_presets(&mut self, args: &Value) -> ToolCallResult {
        use duckx_core::AppPaths;
        use duckx_services::presets::{
            create_preset_from_document, delete_preset_in, list_presets_in, load_preset_in,
            save_preset_in,
        };

        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list");
        let presets_dir = match args.get("dir").and_then(Value::as_str) {
            Some(p) => match self.fs_policy.check_write(Path::new(p)) {
                Ok(safe) => safe,
                Err(e) => return ToolCallResult::err(e),
            },
            None => AppPaths::resolve().presets_dir(),
        };

        match action {
            "list" => {
                let presets = list_presets_in(&presets_dir);
                ToolCallResult::ok_json(json!({
                    "ok": true,
                    "count": presets.len(),
                    "presets": presets,
                }))
            }
            "save" => {
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `name` for presets save");
                };
                let tool_id = args.get("tool_id").and_then(Value::as_str);
                let node_ids: Vec<ObjectId> = match args.get("keys").and_then(Value::as_array) {
                    Some(arr) => {
                        let mut out = Vec::new();
                        for v in arr {
                            let Some(k) = v.as_str() else { continue };
                            out.extend(resolve_object_reference(self.session.document(), k));
                        }
                        out
                    }
                    None => self
                        .session
                        .document()
                        .iter_objects()
                        .filter_map(|(id, _)| {
                            matches!(
                                self.session.document().object_payload(id),
                                Some(Payload::Node(_))
                            )
                            .then_some(id)
                        })
                        .collect(),
                };
                if node_ids.is_empty() {
                    return ToolCallResult::err("No nodes found to save as preset");
                }
                let preset = match create_preset_from_document(
                    self.session.document(),
                    &node_ids,
                    name,
                    "",
                    tool_id.map(ToString::to_string),
                ) {
                    Ok(p) => p,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                if let Err(e) = save_preset_in(&presets_dir, &preset) {
                    return ToolCallResult::err(e.to_string());
                }
                ToolCallResult::ok_json(json!({ "ok": true, "preset": preset }))
            }
            "apply" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for presets apply");
                };
                let preset = match load_preset_in(&presets_dir, id) {
                    Ok(p) => p,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let graph = match decode_node_share_code(&preset.share_code) {
                    Ok(g) => g,
                    Err(e) => return ToolCallResult::err(e.to_string()),
                };
                match self.session.exec(duckx_core::ImportSharedNodes {
                    graph,
                    anchor_center: Vec2::new(x, y),
                }) {
                    duckx_core::OpResult::Done(ids) => ToolCallResult::ok_json(json!({
                        "ok": true,
                        "preset_id": preset.id,
                        "created_count": ids.len(),
                    })),
                    duckx_core::OpResult::Rejected(r) => {
                        ToolCallResult::err(format!("Failed to apply preset: {r:?}"))
                    }
                }
            }
            "remove" | "delete" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolCallResult::err("Missing `id` for presets remove");
                };
                if let Err(e) = delete_preset_in(&presets_dir, id) {
                    return ToolCallResult::err(e.to_string());
                }
                ToolCallResult::ok_json(json!({ "ok": true, "removed": id }))
            }
            other => ToolCallResult::err(format!(
                "Unknown `presets` action `{other}` (expected list, save, apply, or remove)"
            )),
        }
    }

    #[cfg(feature = "render")]
    fn tool_render_node(&mut self, args: &Value) -> ToolCallResult {
        let out_path = args.get("out").and_then(Value::as_str);
        let sink = args.get("sink").and_then(Value::as_str);
        let format_arg = args.get("format").and_then(Value::as_str);
        let max_edge = match args.get("max_edge") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64() {
                Some(n) if n > 0 => Some((n as u32).clamp(64, 16384)),
                _ => return ToolCallResult::err("`max_edge` must be a positive integer"),
            },
        };
        let inline_image = if self.suppress_images() {
            false
        } else {
            args.get("inline_image")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };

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

        if let Some(inst) = self.live_target.clone() {
            let safe_out = match out_path {
                Some(p) => match self.fs_policy.check_write(Path::new(p)) {
                    Ok(s) => Some(s),
                    Err(e) => return ToolCallResult::err(e),
                },
                None => None,
            };
            let req_format = match explicit_format {
                Some(f) => Some(f.as_str().to_string()),
                None => match safe_out.as_ref() {
                    Some(p) if p.extension().is_some() => match crate::output_format_from_path(p) {
                        Ok(f) => Some(f.as_str().to_string()),
                        Err(e) => return ToolCallResult::err(e.message),
                    },
                    _ => None,
                },
            };
            let data = match crate::live_client::send_live_request(
                &inst,
                LiveRequest::RenderNode {
                    sink: sink.map(str::to_string),
                    format: req_format,
                    max_edge,
                    include_preview: inline_image,
                },
            ) {
                Ok(v) => v,
                Err(e) => return ToolCallResult::err(e.message),
            };
            let Some(b64) = data.get("data_base64").and_then(Value::as_str) else {
                return ToolCallResult::err("Live render_node response missing `data_base64`");
            };
            let encoded = match duckx_core::decode_base64(b64) {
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
            let fmt_str = data
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or("png");
            let mime = data
                .get("mime")
                .and_then(Value::as_str)
                .unwrap_or("image/png");
            let is_previewable = duckx_core::OutputImageFormat::parse(fmt_str)
                .is_some_and(|f| f.is_web_previewable());
            let images = if inline_image {
                if is_previewable {
                    vec![(mime.to_string(), encoded.clone())]
                } else if let Some(prev_b64) =
                    data.get("preview_png_base64").and_then(Value::as_str)
                {
                    match duckx_core::decode_base64(prev_b64) {
                        Ok(png) => vec![("image/png".to_string(), png)],
                        Err(e) => return ToolCallResult::err(e),
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let mut info = json!({
                "ok": true,
                "attached": inst.instance_id,
                "sink": data.get("sink").cloned().unwrap_or(Value::Null),
                "format": fmt_str,
                "width": data.get("width").cloned().unwrap_or(Value::Null),
                "height": data.get("height").cloned().unwrap_or(Value::Null),
                "channels": data.get("channels").cloned().unwrap_or(Value::Null),
                "has_alpha": data.get("has_alpha").cloned().unwrap_or(Value::Null),
                "custom_channels": data.get("custom_channels").cloned().unwrap_or_else(|| json!([])),
                "bytes": encoded.len(),
                "epoch": data.get("epoch").cloned().unwrap_or(Value::Null),
            });
            if let Some(raw) = out_path {
                info["out"] = Value::String(raw.to_string());
            }
            return ToolCallResult::ok_with_images(info, images);
        }

        let sink_id = match crate::find_sink(self.session.document(), sink) {
            Ok(id) => id,
            Err(e) => return ToolCallResult::err(e.message),
        };
        let is_ascii_sink = matches!(
            self.session.document().object_payload(sink_id),
            Some(duckx_core::Payload::Node(node))
                if node.kind() == duckx_core::NodeKind::ImageToAscii
        );
        if is_ascii_sink {
            let safe_out = match out_path {
                Some(p) => match self.fs_policy.check_write(Path::new(p)) {
                    Ok(s) => Some(s),
                    Err(e) => return ToolCallResult::err(e),
                },
                None => None,
            };
            let plugins_dir = match args.get("plugins_dir").and_then(Value::as_str) {
                Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                    Ok(safe) => Some(safe),
                    Err(e) => return ToolCallResult::err(e),
                },
                None => None,
            };
            let models_dir = match args.get("models_dir").and_then(Value::as_str) {
                Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                    Ok(safe) => Some(safe),
                    Err(e) => return ToolCallResult::err(e),
                },
                None => None,
            };
            let fonts = crate::discover_fonts_near_cwd();
            let resolution = match max_edge {
                Some(px) => duckx_render::EvalResolution::Preview(
                    duckx_core::PreviewResolution::LongEdge(px),
                ),
                None => duckx_render::EvalResolution::Full,
            };
            let Some(snapshot) = duckx_render::NodeEvalSnapshot::capture_with_fonts(
                self.session.document(),
                sink_id,
                resolution,
                None,
                |_| None,
                &fonts,
            ) else {
                return ToolCallResult::err("Selected node is not a valid ImageToAscii sink");
            };
            let ascii_out = {
                #[cfg(feature = "plugins")]
                {
                    let py_exec =
                        crate::plugins_cmd::CliPythonNodeExecutor::new(plugins_dir, models_dir);
                    let res = duckx_render::eval_ascii_snapshot_blocking(&snapshot, Some(&py_exec));
                    py_exec.shutdown();
                    match res {
                        Ok(d) => d,
                        Err(e) => return ToolCallResult::err(e),
                    }
                }
                #[cfg(not(feature = "plugins"))]
                {
                    let _ = (plugins_dir, models_dir);
                    match duckx_render::eval_ascii_snapshot_blocking(&snapshot, None) {
                        Ok(d) => d,
                        Err(e) => return ToolCallResult::err(e),
                    }
                }
            };
            let plain = ascii_out.to_plain_text();
            if let Some(ref safe) = safe_out {
                if let Some(parent) = safe.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(e) = std::fs::write(safe, &plain) {
                    return ToolCallResult::err(format!("Failed to write `{}`: {e}", safe.display()));
                }
            }
            let sink_key = self
                .session
                .document()
                .object(sink_id)
                .map(|o| o.key().to_string())
                .unwrap_or_default();
            let mut info = json!({
                "ok": true,
                "sink": sink_key,
                "kind": "image_to_ascii",
                "width": ascii_out.width,
                "height": ascii_out.height,
                "text": plain,
            });
            if let Some(raw) = out_path {
                info["out"] = Value::String(raw.to_string());
            }
            return ToolCallResult::ok_json(info);
        }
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
        let resolution = match max_edge {
            Some(px) => duckx_render::EvalResolution::Preview(
                duckx_core::PreviewResolution::LongEdge(px),
            ),
            None => duckx_render::EvalResolution::Full,
        };
        let Some(snapshot) = duckx_render::NodeEvalSnapshot::capture_with_fonts(
            self.session.document(),
            sink_id,
            resolution,
            None,
            |_| None,
            &fonts,
        ) else {
            return ToolCallResult::err("Selected node is not a valid ImageOutput sink");
        };
        let plugins_dir = match args.get("plugins_dir").and_then(Value::as_str) {
            Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                Ok(safe) => Some(safe),
                Err(e) => return ToolCallResult::err(e),
            },
            None => None,
        };
        let models_dir = match args.get("models_dir").and_then(Value::as_str) {
            Some(p) => match self.fs_policy.check_read(Path::new(p)) {
                Ok(safe) => Some(safe),
                Err(e) => return ToolCallResult::err(e),
            },
            None => None,
        };
        let decoded = {
            #[cfg(feature = "plugins")]
            {
                let py_exec = crate::plugins_cmd::CliPythonNodeExecutor::new(plugins_dir, models_dir);
                let res = duckx_render::eval_snapshot_blocking(&snapshot, Some(&py_exec));
                py_exec.shutdown();
                match res {
                    Ok(d) => d,
                    Err(e) => return ToolCallResult::err(e),
                }
            }
            #[cfg(not(feature = "plugins"))]
            {
                let _ = (plugins_dir, models_dir);
                match duckx_render::eval_snapshot_blocking(&snapshot, None) {
                    Ok(d) => d,
                    Err(e) => return ToolCallResult::err(e),
                }
            }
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
            "description": "Manage active .duckx document (`new`, `open`, `save`) or live desktop bridge (`instances`, `attach`, `detach`).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["new", "open", "save", "instances", "attach", "detach"] },
                    "path": { "type": "string" },
                    "target": { "type": "string" },
                    "allow_recovery": { "type": "boolean", "description": "Explicitly allow saving over a package that opened with recovery abnormalities." }
                }
            }
        }),
        json!({
            "name": "exec",
            "description": "Execute JSON command batch with $alias and ref selectors (`Parent/Child`, unique `Name`, `Name#key`); returns `aliases` (when bound), compact delta `observation`, and zero-token-when-clean `critique` (`strict: true` auto-rolls back lint warnings/errors; `text: true` returns raw text without JSON wrapper).\nKey cmds: add_container (alias add_frame), add_path, add_rect, add_ellipse, add_text, add_line, add_node (kind noise is a procedural image), add_object, patch_object, copy_by_keys, cut_by_keys, paste, duplicate_by_keys, delete_by_keys, place_relative(key,anchor_key,relation,gap,align), stack_layout(keys,direction,gap,padding,container_key/frame_key,fit_container/fit_frame), connect_by_keys. Bind with \"as\":\"a\", ref with \"$a\".",
            "inputSchema": {
                "type": "object",
                "required": ["commands"],
                "properties": {
                    "commands": { "type": "array" },
                    "atomic": { "type": "boolean" },
                    "sync_metrics": { "type": "boolean" },
                    "lint": { "type": "boolean" },
                    "strict": { "type": "boolean", "description": "Atomically roll back and return an error if lint finds errors or warnings." },
                    "text": { "type": "boolean", "description": "Return compact plain-text observation and critique instead of JSON." },
                    "save": { "type": "boolean" },
                    "allow_recovery": { "type": "boolean", "description": "Explicitly allow saving when the opened package had recovery abnormalities." },
                    "preview": { "type": ["object", "boolean"] },
                    "label": { "type": "string", "description": "Optional short batch label shown on the live AI cursor badge." },
                    "agent_name": { "type": "string" },
                    "color": { "type": "string", "description": "Optional live AI cursor fill color (hex like '#f46ba3' or preset name like 'blue', 'pink', 'green', 'amber', 'violet', 'red', 'orange', 'teal', 'cyan'). Border and text contrast are resolved automatically from the active theme." },
                    "instant": { "type": "boolean", "description": "Skip staged cursor playback animation in live mode." }
                }
            }
        }),
        json!({
            "name": "inspect",
            "description": "Read-only document/object query, compact non-vision spatial observation (`observe`, or `text: true` on summary/context/get/query/lint), live viewport bounds/center/zoom + visible object count & list (`viewport`, or pass `in_viewport: true` to scope observe/spatial/map/query), 2D spatial relation/occlusion graph (`spatial`), semantic ASCII minimap (`map`, optional `width`/`height`), deterministic layout linter, schema/socket catalog (includes kind noise), flow relationship graph (`flows`, add `text: true` for one line per edge), clipboard snapshot (`clipboard`), or node share encode/decode.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["observe", "spatial", "map", "summary", "full", "context", "viewport", "get", "query", "lint", "schema", "sockets", "flows", "clipboard", "share_encode", "share_decode"]
                    },
                    "text": { "type": "boolean" },
                    "width": { "type": "integer", "description": "Grid columns for `map` mode (default 56, clamped 20..120)." },
                    "height": { "type": "integer", "description": "Grid rows for `map` mode (default 20, clamped 8..60)." },
                    "ref": { "type": "string" },
                    "tree": { "type": "boolean" },
                    "keys": { "type": "array", "items": { "type": "string" } },
                    "kind": { "type": "string" },
                    "cmd": { "type": "string", "description": "Command name filter for `schema` mode (e.g. `add_path`)." },
                    "name": { "type": "string" },
                    "parent": { "type": "string" },
                    "in_rect": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "in_viewport": { "type": "boolean", "description": "Restrict observe/spatial/map/query to objects intersecting the active viewport." },
                    "full": { "type": "boolean" },
                    "sockets": { "type": "boolean" },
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
            "description": "Render canvas, object `ref`, or Container (`container` / alias `frame`) to PNG/JPG/WebP/BMP/TGA/QOI/TIFF/SVG file(s) and/or inline base64 image block. Internal flows whose endpoints both lie inside the exported subtree are included automatically. A Noise node in the document does not block this. Render the noise image with render_node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" } },
                    "ref": { "type": "string" },
                    "container": { "type": "string" },
                    "frame": { "type": "string" },
                    "keys": { "type": "array", "items": { "type": "string" } },
                    "scale": { "type": "number" },
                    "padding": { "type": "number" },
                    "bg": { "type": "string" },
                    "inline_image": { "type": "boolean" },
                    "place_on_canvas": { "type": "boolean", "description": "When true, insert the rasterized image directly onto the canvas (use `replace: true` to replace the source objects)." },
                    "replace": { "type": "boolean" },
                    "name": { "type": "string" }
                }
            }
        }));
        tools.push(json!({
            "name": "render_node",
            "description": "Evaluate an ImageOutput sink (works in both headless and live attached modes), including Python plugin nodes (optional plugins_dir/models_dir) and Noise nodes, and return an inline image, channel info, and/or write to `out` (png, jpeg, tiff, exr, webp, bmp, tga, qoi, hdr, pnm). Pass optional `max_edge` (px) for fast preview renders.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sink": { "type": "string" },
                    "out": { "type": "string" },
                    "format": { "type": "string", "enum": ["png", "jpeg", "tiff", "exr", "webp", "bmp", "tga", "qoi", "hdr", "pnm"] },
                    "max_edge": { "type": "integer", "minimum": 64, "maximum": 16384 },
                    "plugins_dir": { "type": "string" },
                    "models_dir": { "type": "string" },
                    "inline_image": { "type": "boolean" }
                }
            }
        }));
    }
    #[cfg(feature = "plugins")]
    {
        tools.push(json!({
            "name": "plugins",
            "description": "List, enable, disable, remove, check, or run Python add-ons (nodes, tools, duckx.Object renderers, and duckx.Script canvas scripting actions).",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "enable", "disable", "remove", "check", "run", "run_script", "dispatch_events"] },
                    "id": { "type": "string" },
                    "target_kind": { "type": "string", "enum": ["node", "tool", "object", "script", "ui_event"] },
                    "inputs": { "type": "object" },
                    "params": { "type": "object" },
                    "full": { "type": "boolean" },
                    "plugins_dir": { "type": "string" },
                    "models_dir": { "type": "string" },
                    "file": { "type": "string" },
                    "importer": { "type": "string" }
                }
            }
        }));
        tools.push(json!({
            "name": "presets",
            "description": "List, save, apply, or remove reusable Workflow Tool Presets against the active MCP session.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "apply", "remove"] },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "tool_id": { "type": "string" },
                    "keys": { "type": "array", "items": { "type": "string" } },
                    "dir": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                }
            }
        }));
    }
    let _ = std::marker::PhantomData::<ObjectId>;
    tools
}

fn tool_definitions_for_profile(profile: McpProfile) -> Vec<Value> {
    match profile {
        McpProfile::Full => tool_definitions(),
        McpProfile::Compact => vec![
            json!({
                "name": "document",
                "description": "Manage .duckx file (`new`,`open`,`save`) or live window (`instances`,`attach`,`detach`).",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "action": { "type": "string", "enum": ["new", "open", "save", "instances", "attach", "detach"] },
                        "path": { "type": "string" },
                        "target": { "type": "string" },
                        "allow_recovery": { "type": "boolean" }
                    }
                }
            }),
            json!({
                "name": "exec",
                "description": "Run command batch with $alias and ref selectors (`Parent/Child`, unique `Name`). Returns `aliases` when bound; defaults to compact text delta + auto-critique (`strict: true` rolls back on lint warn/error).",
                "inputSchema": {
                    "type": "object",
                    "required": ["commands"],
                    "properties": {
                        "commands": { "type": "array" },
                        "atomic": { "type": "boolean" },
                        "strict": { "type": "boolean" },
                        "text": { "type": "boolean" },
                        "lint": { "type": "boolean" },
                        "save": { "type": "boolean" },
                        "allow_recovery": { "type": "boolean" },
                        "label": { "type": "string" },
                        "agent_name": { "type": "string" },
                        "color": { "type": "string" },
                        "instant": { "type": "boolean" }
                    }
                }
            }),
            json!({
                "name": "inspect",
                "description": "Non-vision canvas inspection: `observe`, `spatial` (margins/occlusion/neighbors), `map` (ASCII grid), `context`, `viewport` (bounds/center/zoom + visible objects), `lint`, `flows`, `get`, `query`, `clipboard`, `schema`, `sockets`.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["observe", "spatial", "map", "context", "viewport", "summary", "get", "query", "lint", "flows", "clipboard", "schema", "sockets"]
                        },
                        "ref": { "type": "string" },
                        "tree": { "type": "boolean" },
                        "keys": { "type": "array", "items": { "type": "string" } },
                        "kind": { "type": "string" },
                        "name": { "type": "string" },
                        "parent": { "type": "string" },
                        "in_rect": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                        "in_viewport": { "type": "boolean" },
                        "width": { "type": "integer" },
                        "height": { "type": "integer" },
                        "text": { "type": "boolean" },
                        "sockets": { "type": "boolean" }
                    }
                }
            }),
            json!({
                "name": "tx",
                "description": "Undo/redo or named checkpoint/rollback snapshots (headless or live).",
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
        ],
    }
}

fn validate_tool_arguments(name: &str, args: &Value) -> Result<(), String> {
    if args.is_null() {
        return Ok(());
    }
    let Some(given) = args.as_object() else {
        return Err("Tool arguments must be a JSON object".to_string());
    };
    let catalog = tool_definitions();
    let Some(def) = catalog
        .iter()
        .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
    else {
        return Ok(());
    };
    let Some(props) = def
        .get("inputSchema")
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
    else {
        return Ok(());
    };
    if let Some(unknown) = given.keys().find(|k| !props.contains_key(*k)) {
        let valid: Vec<&str> = props.keys().map(String::as_str).collect();
        return Err(format!(
            "Unknown argument `{unknown}` for tool `{name}` (valid: {})",
            valid.join(", ")
        ));
    }
    Ok(())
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
    let mut attach: Option<String> = None;
    let mut profile = McpProfile::Full;
    let mut no_images = false;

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
            "--attach" => {
                if let Some(next) = args.get(i + 1)
                    && !next.starts_with('-')
                {
                    attach = Some(next.clone());
                    i += 1;
                } else {
                    attach = Some("auto".to_string());
                }
            }
            "--log" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--log`"))?;
                log = Some(PathBuf::from(v));
            }
            "--profile" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--profile`"))?;
                profile = match v.to_ascii_lowercase().as_str() {
                    "full" => McpProfile::Full,
                    "compact" => McpProfile::Compact,
                    other => {
                        return Err(CliError::usage(format!(
                            "Unknown MCP profile `{other}` (expected `full` or `compact`)"
                        )));
                    }
                };
            }
            "--no-images" => no_images = true,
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
        attach,
        profile,
        no_images,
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
            attach: None,
            ..Default::default()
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
        assert!(exec_body["aliases"]["f"].as_str().is_some(), "{exec_body}");
        assert!(exec_body["aliases"]["r"].as_str().is_some(), "{exec_body}");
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
    fn mcp_inspect_supports_object_reference_and_tree() {
        let mut srv = McpServer::new();
        let add = call(
            &mut srv,
            1,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_frame", "name": "Header Card", "x": 0.0, "y": 0.0, "width": 300.0, "height": 100.0, "as": "hdr" },
                    { "cmd": "add_text", "name": "Title", "text": "Hi", "parent_key": "$hdr", "x": 20.0, "y": 20.0, "as": "t" },
                    { "cmd": "add_rect", "name": "Other", "x": 500.0, "y": 0.0, "width": 80.0, "height": 80.0, "as": "o" },
                    { "cmd": "add_flow", "from": { "key": "$hdr" }, "to": { "key": "$o" }, "label": "next" }
                ]
            }),
        );
        assert_eq!(add["result"]["isError"], false, "{add}");

        let sub = call(
            &mut srv,
            2,
            "inspect",
            json!({ "mode": "summary", "ref": "board.duckx/Header Card" }),
        );
        assert_eq!(sub["result"]["isError"], false, "{sub}");
        let sub_val: Value =
            serde_json::from_str(sub["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sub_val["objects"], 2);
        assert_eq!(sub_val["flows"].as_array().unwrap().len(), 1);

        let got = call(
            &mut srv,
            3,
            "inspect",
            json!({ "mode": "get", "ref": "Header Card", "tree": true }),
        );
        assert_eq!(got["result"]["isError"], false, "{got}");
        let got_arr: Vec<Value> =
            serde_json::from_str(got["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(got_arr.len(), 2);

        let flows = call(
            &mut srv,
            4,
            "inspect",
            json!({ "mode": "flows", "ref": "board.duckx/Header Card", "text": true }),
        );
        assert_eq!(flows["result"]["isError"], false, "{flows}");
        let flows_val: Value =
            serde_json::from_str(flows["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(flows_val["text"].as_str().unwrap().contains("\"next\""));

        // Default inspect omits sockets on plain objects; `sockets: true` restores them.
        let sub_items = sub_val["items"].as_array().unwrap();
        assert!(sub_items.iter().all(|i| i.get("sockets").is_none()));
        let sub_with_sockets = call(
            &mut srv,
            5,
            "inspect",
            json!({ "mode": "summary", "ref": "board.duckx/Header Card", "sockets": true }),
        );
        assert_eq!(sub_with_sockets["result"]["isError"], false, "{sub_with_sockets}");
        let sub_sock_val: Value = serde_json::from_str(
            sub_with_sockets["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert!(
            sub_sock_val["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["kind"].as_str() != Some("container"))
                .all(|i| i.get("sockets").is_some())
        );
    }

    #[cfg(feature = "render")]
    #[test]
    fn mcp_export_supports_ref_and_includes_internal_flows() {
        let mut srv = McpServer::new();
        let add = call(
            &mut srv,
            1,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_frame", "name": "Group 1", "x": 0.0, "y": 0.0, "width": 220.0, "height": 100.0, "as": "g" },
                    { "cmd": "add_rect", "name": "A", "parent_key": "$g", "x": 10.0, "y": 30.0, "width": 40.0, "height": 40.0, "fill": { "r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0 }, "as": "a" },
                    { "cmd": "add_rect", "name": "B", "parent_key": "$g", "x": 160.0, "y": 30.0, "width": 40.0, "height": 40.0, "fill": { "r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0 }, "as": "b" },
                    { "cmd": "add_flow", "from": { "key": "$a", "anchor": "e" }, "to": { "key": "$b", "anchor": "w" }, "style": { "stroke": { "r": 1.0, "g": 0.1, "b": 0.1, "a": 1.0 }, "stroke_width": 6.0 } }
                ]
            }),
        );
        assert_eq!(add["result"]["isError"], false, "{add}");

        // Reject combining ref with frame.
        let bad = call(
            &mut srv,
            2,
            "export",
            json!({ "ref": "board.duckx/Group 1", "frame": "Group 1" }),
        );
        assert_eq!(bad["result"]["isError"], true, "{bad}");

        // Export by ref returns an inline PNG containing the internal red flow.
        let exported = call(
            &mut srv,
            3,
            "export",
            json!({ "ref": "board.duckx/Group 1", "scale": 1.0, "padding": 8.0, "bg": "#ffffff", "inline_image": true }),
        );
        assert_eq!(exported["result"]["isError"], false, "{exported}");
        let img_block = &exported["result"]["content"][1];
        assert_eq!(img_block["type"], "image");
        let b64 = img_block["data"].as_str().unwrap();
        let bytes = {
            let mut out = Vec::new();
            let mut buf = 0u32;
            let mut bits = 0u8;
            for b in b64.bytes() {
                let val = match b {
                    b'A'..=b'Z' => (b - b'A') as u32,
                    b'a'..=b'z' => (b - b'a' + 26) as u32,
                    b'0'..=b'9' => (b - b'0' + 52) as u32,
                    b'+' => 62,
                    b'/' => 63,
                    b'=' | b'\n' | b'\r' | b' ' => continue,
                    other => panic!("invalid base64 byte: {other}"),
                };
                buf = (buf << 6) | val;
                bits += 6;
                if bits >= 8 {
                    bits -= 8;
                    out.push((buf >> bits) as u8);
                }
            }
            out
        };
        let decoded = duckx_render::decode_image_bytes(&bytes).unwrap();
        let has_red_flow = decoded
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 200 && p[1] < 80 && p[2] < 80);
        assert!(has_red_flow, "MCP export by ref should include internal red flow");

        let svg_out = std::env::temp_dir().join(format!(
            "duckx-mcp-svg-export-{}.svg",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&svg_out);
        let svg_res = call(
            &mut srv,
            4,
            "export",
            json!({
                "ref": "board.duckx/Group 1",
                "out": svg_out.display().to_string(),
                "inline_image": true
            }),
        );
        assert_eq!(svg_res["result"]["isError"], false, "{svg_res}");
        let svg_text = std::fs::read_to_string(&svg_out).unwrap();
        assert!(svg_text.contains("<svg"), "{svg_text}");
        assert_eq!(svg_res["result"]["content"][1]["type"], "image");
        let _ = std::fs::remove_file(&svg_out);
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

    #[cfg(feature = "plugins")]
    #[test]
    fn mcp_plugins_and_presets_tools_round_trip() {
        let dir = std::env::temp_dir().join(format!("duckx-mcp-plugins-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugins_dir = dir.join("plugins");
        let presets_dir = dir.join("presets");
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::create_dir_all(&presets_dir).unwrap();

        let mut srv = McpServer::with_config(McpConfig {
            fs_policy: FsPolicy::AllowDir(dir.clone()),
            ..Default::default()
        });

        let list_tools_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })
                    .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        let names: Vec<&str> = list_tools_resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(names.contains(&"plugins"), "{names:?}");
        assert!(names.contains(&"presets"), "{names:?}");

        let plist = call(
            &mut srv,
            2,
            "plugins",
            json!({ "action": "list", "plugins_dir": plugins_dir.display().to_string() }),
        );
        assert_eq!(plist["result"]["isError"], false, "{plist}");

        let _ = call(
            &mut srv,
            3,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_node", "name": "V", "kind": "value", "params": { "value": 42.0 }, "x": 0.0, "y": 0.0 }
                ]
            }),
        );
        let saved = call(
            &mut srv,
            4,
            "presets",
            json!({ "action": "save", "name": "Answer", "dir": presets_dir.display().to_string() }),
        );
        assert_eq!(saved["result"]["isError"], false, "{saved}");
        let saved_body: Value =
            serde_json::from_str(saved["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let preset_id = saved_body["preset"]["id"].as_str().unwrap().to_string();

        let applied = call(
            &mut srv,
            5,
            "presets",
            json!({
                "action": "apply",
                "id": preset_id,
                "dir": presets_dir.display().to_string(),
                "x": 200.0,
                "y": 100.0
            }),
        );
        assert_eq!(applied["result"]["isError"], false, "{applied}");
        assert_eq!(srv.session.document().object_count(), 2);

        let removed = call(
            &mut srv,
            6,
            "presets",
            json!({ "action": "remove", "id": preset_id, "dir": presets_dir.display().to_string() }),
        );
        assert_eq!(removed["result"]["isError"], false, "{removed}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_live_bridge_routes_exec_context_undo_and_detach() {
        use duckx_core::live::{LIVE_PROTOCOL_VERSION, LiveResponse, LiveWireRequest};
        use std::io::BufReader;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let token = "live-test-token-1234".to_string();
        let expected_token = token.clone();

        let server_thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let wire: LiveWireRequest = serde_json::from_str(line.trim()).unwrap();
                assert_eq!(wire.token, expected_token);
                let resp = match wire.request {
                    LiveRequest::Exec {
                        label,
                        color,
                        instant,
                        ..
                    } => {
                        seen.push("exec");
                        assert_eq!(label.as_deref(), Some("Header"));
                        assert_eq!(color.as_deref(), Some("#f46ba3"));
                        assert!(instant);
                        LiveResponse::ok(json!({ "ok": true, "queued_steps": 0, "epoch": 1 }))
                    }
                    LiveRequest::Context => {
                        seen.push("context");
                        LiveResponse::ok(json!({
                            "instance_id": "mock-desktop",
                            "epoch": 1,
                            "tool": "select",
                            "selection": []
                        }))
                    }
                    LiveRequest::Tx { action, .. } => {
                        seen.push("tx");
                        assert_eq!(action, "undo");
                        LiveResponse::ok(json!({ "ok": true, "action": "undo", "changed": true }))
                    }
                    other => panic!("unexpected live request: {other:?}"),
                };
                let out = format!("{}\n", serde_json::to_string(&resp).unwrap());
                stream.write_all(out.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });

        let mut srv = McpServer::new();
        srv.live_target = Some(LiveInstanceInfo {
            version: LIVE_PROTOCOL_VERSION,
            instance_id: "mock-desktop".to_string(),
            pid: std::process::id(),
            addr,
            token,
            file_path: None,
            title: "Mock Desktop".to_string(),
            started_at_ms: 0,
        });

        let exec_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "exec",
                        "arguments": {
                            "commands": [],
                            "label": "Header",
                            "color": "#f46ba3",
                            "instant": true
                        }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(exec_resp["result"]["isError"], false, "{exec_resp}");
        let exec_body: Value =
            serde_json::from_str(exec_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(exec_body["attached"], "mock-desktop");

        let ctx_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "inspect",
                        "arguments": { "mode": "context" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(ctx_resp["result"]["isError"], false, "{ctx_resp}");
        let ctx_body: Value =
            serde_json::from_str(ctx_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(ctx_body["instance_id"], "mock-desktop");

        let undo_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "tx",
                        "arguments": { "action": "undo" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(undo_resp["result"]["isError"], false, "{undo_resp}");
        let undo_body: Value =
            serde_json::from_str(undo_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(undo_body["changed"], true);

        let detach_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "detach" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(detach_resp["result"]["isError"], false, "{detach_resp}");
        assert!(srv.live_target.is_none());

        let headless_ctx: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 5,
                    "method": "tools/call",
                    "params": {
                        "name": "inspect",
                        "arguments": { "mode": "context" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        let h_body: Value =
            serde_json::from_str(headless_ctx["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(h_body["mode"], "headless");

        let seen = server_thread.join().unwrap();
        assert_eq!(seen, vec!["exec", "context", "tx"]);
    }

    #[test]
    fn mcp_save_refuses_recovery_package_without_allow_recovery() {
        let dir = std::env::temp_dir().join(format!(
            "duckx-mcp-recovery-guard-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("damaged.duckx");

        crate::tests::write_test_recovery_duckx(&doc_path);

        let mut srv = McpServer::new();
        let open_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "open", "path": doc_path.display().to_string() }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(open_resp["result"]["isError"], false, "{open_resp}");

        let save_denied: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "save" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(save_denied["result"]["isError"], true, "{save_denied}");
        assert!(
            save_denied["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("recovery"),
            "{save_denied}"
        );

        let save_allowed: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "save", "allow_recovery": true }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(save_allowed["result"]["isError"], false, "{save_allowed}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_save_refuses_newer_app_version_without_allow_recovery() {
        let dir = std::env::temp_dir().join(format!(
            "duckx-mcp-version-guard-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc_path = dir.join("future.duckx");
        crate::tests::write_test_duckx_with_app_version(&doc_path, "99.0.0");

        let mut srv = McpServer::new();
        let open_resp: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "open", "path": doc_path.display().to_string() }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(open_resp["result"]["isError"], false, "{open_resp}");

        let save_denied: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "save" }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(save_denied["result"]["isError"], true, "{save_denied}");
        assert!(
            save_denied["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("99.0.0"),
            "{save_denied}"
        );

        let save_allowed: Value = serde_json::from_str(
            &srv.handle_line(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "document",
                        "arguments": { "action": "save", "allow_recovery": true }
                    }
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(save_allowed["result"]["isError"], false, "{save_allowed}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_exec_observation_auto_critique_strict_rollback_and_inspect_text() {
        let mut srv = McpServer::new();

        // Clean edit with text: true returns compact delta and zero critique lines.
        let clean = call(
            &mut srv,
            1,
            "exec",
            json!({
                "text": true,
                "commands": [
                    { "cmd": "add_frame", "name": "Card", "x": 0.0, "y": 0.0, "width": 300.0, "height": 200.0, "as": "card" },
                    { "cmd": "add_text", "name": "Title", "text": "Hello Local AI", "x": 20.0, "y": 24.0, "width": 200.0, "parent_key": "$card", "as": "title" }
                ]
            }),
        );
        assert_eq!(clean["result"]["isError"], false, "{clean}");
        let clean_txt = clean["result"]["content"][0]["text"].as_str().unwrap();
        assert!(clean_txt.contains("ok epoch=") && clean_txt.contains("(+2 ~0 -0)"), "{clean_txt}");
        assert!(clean_txt.contains("\"Hello Local AI\""), "{clean_txt}");
        assert!(!clean_txt.contains("lint["), "{clean_txt}");

        // Overlapping edit without strict succeeds and appends auto-critique.
        let warn = call(
            &mut srv,
            2,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_rect", "name": "A", "x": 500.0, "y": 0.0, "width": 80.0, "height": 80.0 },
                    { "cmd": "add_rect", "name": "B", "x": 520.0, "y": 10.0, "width": 80.0, "height": 80.0 }
                ]
            }),
        );
        assert_eq!(warn["result"]["isError"], false, "{warn}");
        let warn_body: Value =
            serde_json::from_str(warn["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(warn_body["observation"].as_str().unwrap().contains("(+2 ~0 -0)"));
        assert!(
            warn_body["critique"]
                .as_str()
                .unwrap()
                .contains("SIBLING_OVERLAP")
        );

        // Strict rollback on a fresh server prevents committing overlapping objects.
        let mut strict_srv = McpServer::new();
        let rolled = call(
            &mut strict_srv,
            1,
            "exec",
            json!({
                "strict": true,
                "commands": [
                    { "cmd": "add_rect", "name": "X", "x": 0.0, "y": 0.0, "width": 80.0, "height": 80.0 },
                    { "cmd": "add_rect", "name": "Y", "x": 20.0, "y": 10.0, "width": 80.0, "height": 80.0 }
                ]
            }),
        );
        assert_eq!(rolled["result"]["isError"], true, "{rolled}");
        assert!(
            rolled["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("SIBLING_OVERLAP")
        );
        assert_eq!(strict_srv.session.document().object_count(), 0);

        // inspect mode="observe" and text=true across summary/context/get/query/lint.
        let obs = call(&mut srv, 3, "inspect", json!({ "mode": "observe" }));
        assert_eq!(obs["result"]["isError"], false, "{obs}");
        let obs_txt = obs["result"]["content"][0]["text"].as_str().unwrap();
        assert!(obs_txt.contains("canvas: 4 objects") && obs_txt.contains("\"Card\""), "{obs_txt}");

        let sum_txt = call(&mut srv, 4, "inspect", json!({ "mode": "summary", "text": true }));
        assert!(sum_txt["result"]["content"][0]["text"].as_str().unwrap().starts_with("canvas:"));

        let ctx_txt = call(&mut srv, 5, "inspect", json!({ "mode": "context", "text": true }));
        assert!(ctx_txt["result"]["content"][0]["text"].as_str().unwrap().starts_with("headless "));

        let get_txt = call(&mut srv, 6, "inspect", json!({ "mode": "get", "ref": "Card", "text": true }));
        assert!(get_txt["result"]["content"][0]["text"].as_str().unwrap().contains("\"Card\""));

        let qry_txt = call(&mut srv, 7, "inspect", json!({ "mode": "query", "kind": "path", "text": true }));
        assert!(qry_txt["result"]["content"][0]["text"].as_str().unwrap().contains("objects: 2"));

        let lint_txt = call(&mut srv, 8, "inspect", json!({ "mode": "lint", "text": true }));
        assert!(lint_txt["result"]["content"][0]["text"].as_str().unwrap().contains("SIBLING_OVERLAP"));

        // Step 2: spatial relation graph (text & JSON) and ASCII minimap.
        let sp_txt = call(&mut srv, 9, "inspect", json!({ "mode": "spatial", "text": true }));
        let sp_str = sp_txt["result"]["content"][0]["text"].as_str().unwrap();
        assert!(sp_str.contains("spatial: 4 objects") && sp_str.contains("OVERLAPS"), "{sp_str}");

        let sp_json = call(&mut srv, 10, "inspect", json!({ "mode": "spatial" }));
        let sp_val: Value =
            serde_json::from_str(sp_json["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sp_val["objects"], 4);
        assert_eq!(sp_val["occlusions"].as_array().unwrap().len(), 1);

        let map_txt = call(
            &mut srv,
            11,
            "inspect",
            json!({ "mode": "map", "width": 48, "height": 16 }),
        );
        let map_str = map_txt["result"]["content"][0]["text"].as_str().unwrap();
        assert!(map_str.contains("grid 48x16") && map_str.contains("overlaps:") && map_str.contains("legend:"), "{map_str}");
    }

    #[test]
    fn mcp_live_observe_context_text_and_exec_strict_round_trip() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let token = "live-observe-tok".to_string();

        let server_thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let wire: duckx_core::live::LiveWireRequest =
                    serde_json::from_str(line.trim()).unwrap();
                let resp = match wire.request {
                    LiveRequest::Exec { strict, .. } => {
                        assert!(strict);
                        seen.push("exec_strict");
                        duckx_core::live::LiveResponse::ok(json!({
                            "ok": true,
                            "observation": "ok epoch=3 objects=1 (+1 ~0 -0)"
                        }))
                    }
                    LiveRequest::Inspect { mode, text, .. } if mode == "observe" => {
                        assert!(text);
                        seen.push("observe");
                        duckx_core::live::LiveResponse::ok(json!({
                            "text": "canvas: 1 objects"
                        }))
                    }
                    LiveRequest::Inspect { mode, text, .. } if mode == "context" => {
                        assert!(text);
                        seen.push("context_text");
                        duckx_core::live::LiveResponse::ok(json!({
                            "text": "live mock-desktop \"Board\" epoch=3"
                        }))
                    }
                    LiveRequest::Inspect { mode, text, .. } if mode == "spatial" => {
                        assert!(text);
                        seen.push("spatial");
                        duckx_core::live::LiveResponse::ok(json!({
                            "text": "spatial: 1 objects (no pairwise relations)"
                        }))
                    }
                    LiveRequest::Inspect {
                        mode,
                        text,
                        width,
                        height,
                        ..
                    } if mode == "map" => {
                        assert!(text);
                        assert_eq!(width, Some(40));
                        assert_eq!(height, Some(14));
                        seen.push("map");
                        duckx_core::live::LiveResponse::ok(json!({
                            "text": "map [0,0]..[100,100] (grid 40x14, 1 cell ≈ 2.5x7.1px):"
                        }))
                    }
                    other => panic!("unexpected live request: {other:?}"),
                };
                let out = format!("{}\n", serde_json::to_string(&resp).unwrap());
                stream.write_all(out.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });

        let mut srv = McpServer::new();
        srv.live_target = Some(LiveInstanceInfo {
            version: duckx_core::live::LIVE_PROTOCOL_VERSION,
            instance_id: "mock-desktop".to_string(),
            pid: std::process::id(),
            addr,
            token,
            file_path: None,
            title: "Board".to_string(),
            started_at_ms: 0,
        });

        let ex = call(
            &mut srv,
            1,
            "exec",
            json!({ "commands": [], "strict": true, "text": true }),
        );
        assert_eq!(ex["result"]["isError"], false, "{ex}");
        assert_eq!(
            ex["result"]["content"][0]["text"].as_str().unwrap(),
            "ok epoch=3 objects=1 (+1 ~0 -0)"
        );

        let ob = call(&mut srv, 2, "inspect", json!({ "mode": "observe" }));
        assert_eq!(ob["result"]["isError"], false, "{ob}");
        assert_eq!(
            ob["result"]["content"][0]["text"].as_str().unwrap(),
            "canvas: 1 objects"
        );

        let cx = call(&mut srv, 3, "inspect", json!({ "mode": "context", "text": true }));
        assert_eq!(cx["result"]["isError"], false, "{cx}");
        assert_eq!(
            cx["result"]["content"][0]["text"].as_str().unwrap(),
            "live mock-desktop \"Board\" epoch=3"
        );

        let sp = call(&mut srv, 4, "inspect", json!({ "mode": "spatial", "text": true }));
        assert_eq!(sp["result"]["isError"], false, "{sp}");
        assert_eq!(
            sp["result"]["content"][0]["text"].as_str().unwrap(),
            "spatial: 1 objects (no pairwise relations)"
        );

        let mp = call(
            &mut srv,
            5,
            "inspect",
            json!({ "mode": "map", "width": 40, "height": 14 }),
        );
        assert_eq!(mp["result"]["isError"], false, "{mp}");
        assert!(
            mp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("grid 40x14")
        );

        assert_eq!(
            server_thread.join().unwrap(),
            vec!["exec_strict", "observe", "context_text", "spatial", "map"]
        );
    }

    #[test]
    fn mcp_compact_profile_exposes_four_tools_defaults_text_and_suppresses_images() {
        let cfg = parse_mcp_args_with_env(
            &["--profile".into(), "compact".into(), "--no-images".into()],
            None,
        )
        .unwrap();
        assert_eq!(cfg.profile, McpProfile::Compact);
        assert!(cfg.no_images);
        assert!(parse_mcp_args_with_env(&["--profile".into(), "bogus".into()], None).is_err());

        let mut full_srv = McpServer::new();
        let full_list: Value = serde_json::from_str(
            &full_srv
                .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap(),
        )
        .unwrap();
        let full_bytes = serde_json::to_string(&full_list).unwrap().len();

        let mut srv = McpServer::with_config(cfg);
        let list: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap(),
        )
        .unwrap();
        let compact_bytes = serde_json::to_string(&list).unwrap().len();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names, vec!["document", "exec", "inspect", "tx"]);
        assert!(compact_bytes < full_bytes, "{compact_bytes} >= {full_bytes}");

        // Compact exec defaults to raw text observation without passing text: true.
        let ex = call(
            &mut srv,
            2,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_rect", "name": "Card", "x": 0.0, "y": 0.0, "width": 120.0, "height": 60.0 }
                ]
            }),
        );
        assert_eq!(ex["result"]["isError"], false, "{ex}");
        assert!(
            ex["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("ok epoch=")
        );

        // Compact inspect defaults to raw text.
        let insp = call(&mut srv, 3, "inspect", json!({ "mode": "spatial" }));
        assert_eq!(insp["result"]["isError"], false, "{insp}");
        assert!(
            insp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("spatial: ")
        );
    }

    #[test]
    fn mcp_rejects_unknown_tool_arguments_with_valid_list() {
        let mut srv = McpServer::new();
        let bad_exec = call(&mut srv, 1, "exec", json!({ "cmd": [] }));
        assert_eq!(bad_exec["result"]["isError"], true, "{bad_exec}");
        let msg = bad_exec["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg.contains("Unknown argument `cmd`") && msg.contains("commands"), "{msg}");

        let bad_insp = call(&mut srv, 2, "inspect", json!({ "mode": "map", "cols": 40 }));
        assert_eq!(bad_insp["result"]["isError"], true, "{bad_insp}");
        let msg2 = bad_insp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(msg2.contains("Unknown argument `cols`") && msg2.contains("width"), "{msg2}");

        let cmd_schema = call(&mut srv, 3, "inspect", json!({ "mode": "schema", "cmd": "add_path" }));
        assert_eq!(cmd_schema["result"]["isError"], false, "{cmd_schema}");
        let text = cmd_schema["result"]["content"][0]["text"].as_str().unwrap();
        let val: Value = serde_json::from_str(text).unwrap();
        assert_eq!(val["cmd"], "add_path");
    }

    #[test]
    fn mcp_live_tx_forwards_checkpoint_rollback_and_list_checkpoints() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let token = "live-tx-tok".to_string();

        let server_thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let wire: duckx_core::live::LiveWireRequest =
                    serde_json::from_str(line.trim()).unwrap();
                let resp = match wire.request {
                    LiveRequest::Tx { action, tag } => {
                        seen.push((action.clone(), tag.clone()));
                        duckx_core::live::LiveResponse::ok(json!({
                            "ok": true,
                            "action": action,
                            "tag": tag,
                            "tags": ["before"],
                        }))
                    }
                    other => panic!("unexpected live request: {other:?}"),
                };
                let out = format!("{}\n", serde_json::to_string(&resp).unwrap());
                stream.write_all(out.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });

        let mut srv = McpServer::new();
        srv.live_target = Some(LiveInstanceInfo {
            version: duckx_core::live::LIVE_PROTOCOL_VERSION,
            instance_id: "mock-desktop".to_string(),
            pid: std::process::id(),
            addr,
            token,
            file_path: None,
            title: "Board".to_string(),
            started_at_ms: 0,
        });

        assert_eq!(
            call(&mut srv, 1, "tx", json!({ "action": "checkpoint", "tag": "before" }))["result"]["isError"],
            false
        );
        assert_eq!(
            call(&mut srv, 2, "tx", json!({ "action": "list_checkpoints" }))["result"]["isError"],
            false
        );
        assert_eq!(
            call(&mut srv, 3, "tx", json!({ "action": "rollback", "tag": "before" }))["result"]["isError"],
            false
        );

        assert_eq!(
            server_thread.join().unwrap(),
            vec![
                ("checkpoint".to_string(), Some("before".to_string())),
                ("list_checkpoints".to_string(), None),
                ("rollback".to_string(), Some("before".to_string())),
            ]
        );
    }

    #[cfg(feature = "render")]
    #[test]
    fn mcp_live_export_and_exec_preview_forward_to_live_bridge() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let dir = std::env::temp_dir().join(format!(
            "duckx_mcp_live_export_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("live_out.png");

        // Minimal 1x1 PNG encoded in base64
        let decoded = duckx_render::DecodedImage::new_rgba(
            1,
            1,
            std::sync::Arc::from(vec![255u8, 128u8, 0u8, 255u8]),
        );
        let png_bytes = duckx_render::encode_png(&decoded).unwrap();
        let png_b64 = duckx_core::encode_base64(&png_bytes);
        let png_b64_srv = png_b64.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let token = "tok_live_export_1234567890".to_string();
        let expected_token = token.clone();

        let server_thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let wire: duckx_core::live::LiveWireRequest =
                    serde_json::from_str(line.trim()).unwrap();
                assert_eq!(wire.token, expected_token);
                let resp = match wire.request {
                    LiveRequest::Export { format, .. } => {
                        seen.push(format!("export:{}", format.unwrap_or_default()));
                        duckx_core::live::LiveResponse::ok(json!({
                            "ok": true,
                            "format": "png",
                            "mime": "image/png",
                            "width": 1,
                            "height": 1,
                            "bytes": 1,
                            "data_base64": png_b64_srv,
                            "epoch": 5,
                        }))
                    }
                    LiveRequest::Exec { .. } => {
                        seen.push("exec".to_string());
                        duckx_core::live::LiveResponse::ok(json!({
                            "ok": true,
                            "results": [],
                            "epoch": 5,
                            "dirty": true,
                            "observation": "ok epoch=5 objects=1 (+1 ~0 -0)",
                        }))
                    }
                    other => panic!("unexpected live request: {other:?}"),
                };
                let out = format!("{}\n", serde_json::to_string(&resp).unwrap());
                stream.write_all(out.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            seen
        });

        let mut srv = McpServer::with_config(McpConfig {
            fs_policy: FsPolicy::AllowDir(dir.clone()),
            ..McpConfig::default()
        });
        srv.live_target = Some(LiveInstanceInfo {
            version: duckx_core::live::LIVE_PROTOCOL_VERSION,
            instance_id: "mock-desktop".to_string(),
            pid: std::process::id(),
            addr,
            token,
            file_path: None,
            title: "Board".to_string(),
            started_at_ms: 0,
        });

        // 1. Inline live export
        let exp_inline = call(&mut srv, 1, "export", json!({ "inline_image": true }));
        assert_eq!(exp_inline["result"]["isError"], false, "{exp_inline}");
        assert_eq!(exp_inline["result"]["content"][1]["type"], "image");
        assert_eq!(exp_inline["result"]["content"][1]["data"], png_b64);

        // 2. File write live export
        let exp_file = call(
            &mut srv,
            2,
            "export",
            json!({ "out": out_file.to_string_lossy(), "inline_image": false }),
        );
        assert_eq!(exp_file["result"]["isError"], false, "{exp_file}");
        assert_eq!(std::fs::read(&out_file).unwrap(), png_bytes);

        // 3. Exec with preview returns inline PNG block
        let exec_prev = call(
            &mut srv,
            3,
            "exec",
            json!({
                "commands": [],
                "preview": true,
            }),
        );
        assert_eq!(exec_prev["result"]["isError"], false, "{exec_prev}");
        assert_eq!(exec_prev["result"]["content"][1]["type"], "image");
        assert_eq!(exec_prev["result"]["content"][1]["data"], png_b64);

        assert_eq!(
            server_thread.join().unwrap(),
            vec![
                "export:png".to_string(),
                "export:png".to_string(),
                "exec".to_string(),
                "export:png".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_clipboard_copy_inspect_paste_cut_duplicate_delete() {
        let mut srv = McpServer::new();
        let r = call(
            &mut srv,
            1,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_rect", "name": "Card", "x": 10.0, "y": 20.0, "width": 80.0, "height": 40.0, "as": "r" },
                    { "cmd": "copy_by_keys", "keys": ["$r"] },
                    { "cmd": "paste", "x": 200.0, "y": 100.0, "as": "p" },
                    { "cmd": "duplicate_by_keys", "keys": ["$p"], "offset_x": 30.0, "offset_y": 30.0, "as": "d" }
                ]
            }),
        );
        assert_eq!(r["result"]["isError"], false, "{r}");
        let r_payload: Value =
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let card_key = r_payload["aliases"]["r"].as_str().unwrap().to_string();

        let insp = call(&mut srv, 2, "inspect", json!({ "mode": "clipboard", "full": true }));
        assert_eq!(insp["result"]["isError"], false, "{insp}");
        let clip_json: Value =
            serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(clip_json["has_clipboard"], true);
        assert_eq!(clip_json["count"], 1);
        assert!(clip_json["bundle_base64"].as_str().is_some());

        let r2 = call(
            &mut srv,
            3,
            "exec",
            json!({
                "commands": [
                    { "cmd": "cut_by_keys", "keys": [card_key] },
                    { "cmd": "paste", "in_place": true }
                ]
            }),
        );
        assert_eq!(r2["result"]["isError"], false, "{r2}");
    }

    #[test]
    fn mcp_inspect_viewport_counts_visible_objects_and_filters_query() {
        let mut srv = McpServer::new();
        let r = call(
            &mut srv,
            1,
            "exec",
            json!({
                "commands": [
                    { "cmd": "add_rect", "name": "Visible", "x": 10.0, "y": 10.0, "width": 80.0, "height": 40.0 },
                    { "cmd": "add_rect", "name": "FarAway", "x": 5000.0, "y": 5000.0, "width": 80.0, "height": 40.0 }
                ]
            }),
        );
        assert_eq!(r["result"]["isError"], false, "{r}");

        let vp = call(&mut srv, 2, "inspect", json!({ "mode": "viewport" }));
        assert_eq!(vp["result"]["isError"], false, "{vp}");
        let vp_json: Value =
            serde_json::from_str(vp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(vp_json["total_objects"], 2);
        assert_eq!(vp_json["visible_count"], 1);
        assert_eq!(vp_json["objects"][0]["name"], "Visible");

        let q = call(
            &mut srv,
            3,
            "inspect",
            json!({ "mode": "query", "in_viewport": true }),
        );
        assert_eq!(q["result"]["isError"], false, "{q}");
        let q_items: Value =
            serde_json::from_str(q["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let arr = q_items.as_array().expect("query array");
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "Visible");
    }
}
