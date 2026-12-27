//! `duckx-cli presets <list|save|apply|remove>` subcommands.
//!
//! Operates on reusable Node Graph Workflow Tool Presets stored in
//! `AppPaths::presets_dir()` (`<presets_dir>/<id>.json`) using `duckx-core`'s
//! verified share-code format so presets work identically in Desktop, default
//! CLI builds, and `--no-default-features`.

use std::fs;
use std::path::{Path, PathBuf};

use duckx_core::{
    AppPaths, ImportSharedNodes, ObjectId, Payload, SaveOptions, Session, ShareEncodeOptions, Vec2,
    decode_node_share_code, encode_nodes_share_code, save_duckx_to_path,
};
use serde::{Deserialize, Serialize};

use crate::{CliError, load_package_for_mutation, load_package_from_path};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PresetRecord {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_id: Option<String>,
    #[serde(default)]
    node_count: usize,
    share_code: String,
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "workflow-preset".to_string()
    } else {
        trimmed
    }
}

fn presets_usage() -> &'static str {
    "Usage:
  duckx-cli presets list [--presets-dir <dir>] [--json]
  duckx-cli presets save <file.duckx> --name <name> [--keys k1,k2] [--tool <id>] [--description <text>] [--presets-dir <dir>] [--json]
  duckx-cli presets apply <preset-id> <file.duckx> [--x <f32>] [--y <f32>] [--out <out.duckx>] [--create] [--presets-dir <dir>] [--json]
  duckx-cli presets remove <preset-id> [--presets-dir <dir>] [--json]"
}

fn default_presets_dir() -> PathBuf {
    AppPaths::resolve().presets_dir()
}

fn list_presets_in(dir: &Path) -> Vec<PresetRecord> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| !e.eq_ignore_ascii_case("json"))
                .unwrap_or(true)
        {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(mut rec) = serde_json::from_str::<PresetRecord>(&raw) else {
            continue;
        };
        if rec.id.trim().is_empty()
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            rec.id = slugify_id(stem);
        }
        if rec.node_count == 0
            && let Ok(g) = decode_node_share_code(&rec.share_code)
        {
            rec.node_count = g.nodes.len();
        }
        items.push(rec);
    }
    items.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

pub(crate) fn cmd_presets(args: &[String]) -> Result<String, CliError> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(presets_usage()));
    };
    match sub {
        "list" => cmd_presets_list(&args[1..]),
        "save" => cmd_presets_save(&args[1..]),
        "apply" => cmd_presets_apply(&args[1..]),
        "remove" | "delete" | "rm" => cmd_presets_remove(&args[1..]),
        "-h" | "--help" | "help" => Ok(presets_usage().to_string()),
        other => Err(CliError::usage(format!(
            "Unknown `presets` subcommand `{other}`\n\n{}",
            presets_usage()
        ))),
    }
}

fn cmd_presets_list(args: &[String]) -> Result<String, CliError> {
    let mut dir = default_presets_dir();
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--presets-dir" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err(CliError::usage("--presets-dir requires a path"));
                };
                dir = PathBuf::from(val);
            }
            "--json" => as_json = true,
            other => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{other}` for `presets list`"
                )));
            }
        }
        i += 1;
    }

    let presets = list_presets_in(&dir);
    if as_json {
        return serde_json::to_string_pretty(&serde_json::json!({
            "presets_dir": dir,
            "count": presets.len(),
            "presets": presets,
        }))
        .map_err(|e| CliError::io(e.to_string()));
    }
    if presets.is_empty() {
        return Ok(format!("No workflow presets in `{}`.", dir.display()));
    }
    let mut lines = Vec::with_capacity(presets.len() + 1);
    lines.push(format!(
        "Workflow presets in `{}` ({}):",
        dir.display(),
        presets.len()
    ));
    for p in &presets {
        let tool = p
            .tool_id
            .as_deref()
            .map(|t| format!(" [tool:{t}]"))
            .unwrap_or_default();
        lines.push(format!(
            "  {}  {} ({} nodes){tool}",
            p.id, p.name, p.node_count
        ));
    }
    Ok(lines.join("\n"))
}

fn cmd_presets_save(args: &[String]) -> Result<String, CliError> {
    let mut file_path: Option<PathBuf> = None;
    let mut name: Option<String> = None;
    let mut keys: Vec<String> = Vec::new();
    let mut tool_id: Option<String> = None;
    let mut description = String::new();
    let mut dir = default_presets_dir();
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--name requires a value"));
                };
                name = Some(v.clone());
            }
            "--keys" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--keys requires comma-separated keys"));
                };
                keys.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from),
                );
            }
            "--tool" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--tool requires a tool id"));
                };
                tool_id = Some(v.trim().to_ascii_lowercase());
            }
            "--description" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--description requires text"));
                };
                description = v.clone();
            }
            "--presets-dir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--presets-dir requires a path"));
                };
                dir = PathBuf::from(v);
            }
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{a}` for `presets save`"
                )));
            }
            a => {
                if file_path.is_none() {
                    file_path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(format!("Unexpected argument `{a}`")));
                }
            }
        }
        i += 1;
    }

    let Some(file_path) = file_path else {
        return Err(CliError::usage(presets_usage()));
    };
    let Some(name) = name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Err(CliError::usage("`presets save` requires `--name <name>`"));
    };

    let pkg = load_package_from_path(&file_path)?;
    let doc = &pkg.document;
    let node_ids: Vec<ObjectId> = if keys.is_empty() {
        doc.stack_order()
            .into_iter()
            .filter(|&id| matches!(doc.object_payload(id), Some(Payload::Node(_))))
            .collect()
    } else {
        let mut resolved = Vec::with_capacity(keys.len());
        for k in &keys {
            let Some(id) = doc.object_by_key(k) else {
                return Err(CliError::not_found(format!("No object with key `{k}`")));
            };
            resolved.push(id);
        }
        resolved
    };

    if node_ids.is_empty() {
        return Err(CliError::exec("Document contains no nodes to save as preset"));
    }

    let encoded = encode_nodes_share_code(doc, &node_ids, ShareEncodeOptions::default())
        .map_err(|e| CliError::exec(e.to_string()))?;
    let decoded = decode_node_share_code(&encoded.code)
        .map_err(|e| CliError::exec(e.to_string()))?;

    let id = slugify_id(&name);
    let rec = PresetRecord {
        id: id.clone(),
        name,
        description,
        tool_id: tool_id.filter(|t| !t.is_empty()),
        node_count: decoded.nodes.len(),
        share_code: encoded.code,
    };

    fs::create_dir_all(&dir).map_err(|e| CliError::io(e.to_string()))?;
    let out_path = dir.join(format!("{id}.json"));
    let body =
        serde_json::to_string_pretty(&rec).map_err(|e| CliError::io(e.to_string()))?;
    fs::write(&out_path, body).map_err(|e| CliError::io(e.to_string()))?;

    if as_json {
        return serde_json::to_string_pretty(&serde_json::json!({
            "saved": out_path,
            "preset": rec,
        }))
        .map_err(|e| CliError::io(e.to_string()));
    }
    Ok(format!(
        "Saved workflow preset `{}` ({} nodes) to `{}`.",
        rec.id,
        rec.node_count,
        out_path.display()
    ))
}

fn cmd_presets_apply(args: &[String]) -> Result<String, CliError> {
    let mut preset_id: Option<String> = None;
    let mut file_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut create = false;
    let mut allow_recovery = false;
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut dir = default_presets_dir();
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--x" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--x requires a float"));
                };
                x = v
                    .parse::<f32>()
                    .map_err(|_| CliError::usage(format!("Invalid --x `{v}`")))?;
            }
            "--y" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--y requires a float"));
                };
                y = v
                    .parse::<f32>()
                    .map_err(|_| CliError::usage(format!("Invalid --y `{v}`")))?;
            }
            "--out" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--out requires a path"));
                };
                out_path = Some(PathBuf::from(v));
            }
            "--create" => create = true,
            "--allow-recovery" => allow_recovery = true,
            "--presets-dir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--presets-dir requires a path"));
                };
                dir = PathBuf::from(v);
            }
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{a}` for `presets apply`"
                )));
            }
            a => {
                if preset_id.is_none() {
                    preset_id = Some(a.to_string());
                } else if file_path.is_none() {
                    file_path = Some(PathBuf::from(a));
                } else {
                    return Err(CliError::usage(format!("Unexpected argument `{a}`")));
                }
            }
        }
        i += 1;
    }

    let (Some(preset_id), Some(file_path)) = (preset_id, file_path) else {
        return Err(CliError::usage(presets_usage()));
    };

    let slug = slugify_id(&preset_id);
    let preset_path = dir.join(format!("{slug}.json"));
    if !preset_path.is_file() {
        return Err(CliError::not_found(format!(
            "No preset `{preset_id}` in `{}`",
            dir.display()
        )));
    }
    let raw = fs::read_to_string(&preset_path).map_err(|e| CliError::io(e.to_string()))?;
    let rec: PresetRecord =
        serde_json::from_str(&raw).map_err(|e| CliError::parse(e.to_string()))?;
    let graph = decode_node_share_code(&rec.share_code)
        .map_err(|e| CliError::parse(e.to_string()))?;

    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    let saved_view = if file_path.exists() {
        let pkg = load_package_for_mutation(&file_path, allow_recovery)?;
        session.replace_document(pkg.document);
        session.select_set(pkg.selection);
        pkg.view.and_then(|v| match v {
            duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
            _ => None,
        })
    } else if create {
        None
    } else {
        return Err(CliError::not_found(format!(
            "Document `{}` does not exist (pass --create to create it)",
            file_path.display()
        )));
    };

    let imported_ids = match session.exec(ImportSharedNodes {
        graph,
        anchor_center: Vec2::new(x, y),
    }) {
        duckx_core::OpResult::Done(ids) => ids,
        duckx_core::OpResult::Rejected(r) => {
            return Err(CliError::exec(format!(
                "Failed to import preset `{preset_id}`: {r:?}"
            )));
        }
    };

    let imported_keys: Vec<String> = imported_ids
        .iter()
        .filter_map(|&id| session.document().object(id).map(|o| o.key().to_string()))
        .collect();

    let target_path = out_path.unwrap_or(file_path);
    let options = SaveOptions {
        view: saved_view,
        selection: session.selection().iter().collect(),
        app_name: Some("duckx-cli".to_string()),
        app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
    };
    crate::backup_existing_file_best_effort(&target_path);
    save_duckx_to_path(&target_path, session.document(), options)
        .map_err(|e| CliError::io(e.to_string()))?;

    if as_json {
        return serde_json::to_string_pretty(&serde_json::json!({
            "preset_id": rec.id,
            "name": rec.name,
            "imported_count": imported_keys.len(),
            "imported_keys": imported_keys,
            "out": target_path,
        }))
        .map_err(|e| CliError::io(e.to_string()));
    }
    Ok(format!(
        "Applied preset `{}` ({} nodes) into `{}`.",
        rec.id,
        imported_keys.len(),
        target_path.display()
    ))
}

fn cmd_presets_remove(args: &[String]) -> Result<String, CliError> {
    let mut preset_id: Option<String> = None;
    let mut dir = default_presets_dir();
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--presets-dir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(CliError::usage("--presets-dir requires a path"));
                };
                dir = PathBuf::from(v);
            }
            "--json" => as_json = true,
            a if a.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{a}` for `presets remove`"
                )));
            }
            a => {
                if preset_id.is_none() {
                    preset_id = Some(a.to_string());
                } else {
                    return Err(CliError::usage(format!("Unexpected argument `{a}`")));
                }
            }
        }
        i += 1;
    }

    let Some(preset_id) = preset_id else {
        return Err(CliError::usage(presets_usage()));
    };
    let slug = slugify_id(&preset_id);
    let path = dir.join(format!("{slug}.json"));
    if !path.is_file() {
        return Err(CliError::not_found(format!(
            "No preset `{preset_id}` in `{}`",
            dir.display()
        )));
    }
    fs::remove_file(&path).map_err(|e| CliError::io(e.to_string()))?;

    if as_json {
        return serde_json::to_string_pretty(&serde_json::json!({
            "removed": slug,
        }))
        .map_err(|e| CliError::io(e.to_string()));
    }
    Ok(format!("Removed workflow preset `{slug}`."))
}
