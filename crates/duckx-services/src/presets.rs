//! Reusable Node Graph **Workflow Tool Presets** (`AppPaths::presets_dir()`).
//!
//! Each preset stores a verified portable node subgraph (`duckx://n1/...` share
//! code via `duckx_core::share`) alongside display metadata and an optional
//! `tool_id` binding (`"ocr"`, `"upscale"`, `"remove-bg"`, `"translate"`, etc.),
//! so users can save any multi-node Rust + Python AI graph once and stamp it
//! onto any canvas or bind it as a tool preset in Settings or `duckx-cli`.

use std::fs;
use std::path::{Path, PathBuf};

use duckx_core::share::{
    ShareEncodeOptions, SharedNodeGraph, decode_node_share_code, encode_nodes_share_code,
};
use duckx_core::{AppPaths, Document, ObjectId};
use serde::{Deserialize, Serialize};

/// Errors returned while listing, saving, decoding, or deleting workflow presets.
#[derive(Debug)]
pub enum PresetError {
    Invalid(String),
    NotFound(String),
    Io(String),
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(msg) => write!(f, "Invalid workflow preset: {msg}"),
            Self::NotFound(msg) => write!(f, "Workflow preset not found: {msg}"),
            Self::Io(msg) => write!(f, "Workflow preset I/O error: {msg}"),
        }
    }
}

impl std::error::Error for PresetError {}

impl From<std::io::Error> for PresetError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// On-disk JSON representation of a saved reusable Node Graph preset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPreset {
    /// Filesystem-safe slug identifier (filename stem `<id>.json`).
    pub id: String,
    /// User-facing display name (e.g. `"Upscale 2x + Sharpen"`).
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Optional tool binding hint (e.g. `"ocr"`, `"upscale"`, `"remove-bg"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
    /// Number of nodes captured inside [`Self::share_code`].
    #[serde(default)]
    pub node_count: usize,
    /// Verified portable node graph (`duckx://n1/...`) supporting all built-in,
    /// `NodeGroup`, `Reroute`, and `Custom` (Python AI) nodes & wires.
    pub share_code: String,
}

impl WorkflowPreset {
    /// Decodes the embedded share code into an importable [`SharedNodeGraph`].
    pub fn decode_graph(&self) -> Result<SharedNodeGraph, PresetError> {
        decode_node_share_code(&self.share_code).map_err(|e| PresetError::Invalid(e.to_string()))
    }
}

/// Converts a display name into a clean lowercase filesystem-safe slug.
pub fn slugify_preset_id(raw: &str) -> String {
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

/// Captures `node_ids` (and any internal `NodeGroup` children + internal wires)
/// from `doc` into a new [`WorkflowPreset`].
pub fn create_preset_from_document(
    doc: &Document,
    node_ids: &[ObjectId],
    name: impl Into<String>,
    description: impl Into<String>,
    tool_id: Option<String>,
) -> Result<WorkflowPreset, PresetError> {
    let name = name.into().trim().to_string();
    if name.is_empty() {
        return Err(PresetError::Invalid("Preset name cannot be empty".into()));
    }
    let encoded = encode_nodes_share_code(doc, node_ids, ShareEncodeOptions::default())
        .map_err(|e| PresetError::Invalid(e.to_string()))?;
    let decoded =
        decode_node_share_code(&encoded.code).map_err(|e| PresetError::Invalid(e.to_string()))?;
    let tool_id = tool_id
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty());
    Ok(WorkflowPreset {
        id: slugify_preset_id(&name),
        name,
        description: description.into().trim().to_string(),
        tool_id,
        node_count: decoded.nodes.len(),
        share_code: encoded.code,
    })
}

fn preset_file_path(dir: &Path, id: &str) -> Result<PathBuf, PresetError> {
    let slug = slugify_preset_id(id);
    if slug.is_empty() {
        return Err(PresetError::Invalid("Preset id cannot be empty".into()));
    }
    Ok(dir.join(format!("{slug}.json")))
}

/// Lists all valid workflow presets inside `dir`, sorted by display name.
pub fn list_presets_in(dir: &Path) -> Vec<WorkflowPreset> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut presets = Vec::new();
    for entry in read_dir.flatten() {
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
        let Ok(mut preset) = serde_json::from_str::<WorkflowPreset>(&raw) else {
            continue;
        };
        if preset.id.trim().is_empty()
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            preset.id = slugify_preset_id(stem);
        }
        if preset.node_count == 0
            && let Ok(graph) = preset.decode_graph()
        {
            preset.node_count = graph.nodes.len();
        }
        presets.push(preset);
    }
    presets.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    presets
}

/// Lists all presets in the default `AppPaths::resolve().presets_dir()`.
pub fn list_default_presets() -> Vec<WorkflowPreset> {
    list_presets_in(&AppPaths::resolve().presets_dir())
}

/// Loads a single preset by id from `dir`.
pub fn load_preset_in(dir: &Path, id: &str) -> Result<WorkflowPreset, PresetError> {
    let path = preset_file_path(dir, id)?;
    if !path.is_file() {
        return Err(PresetError::NotFound(format!(
            "No preset `{id}` in `{}`",
            dir.display()
        )));
    }
    let raw = fs::read_to_string(&path)?;
    serde_json::from_str(&raw).map_err(|e| PresetError::Invalid(e.to_string()))
}

/// Saves `preset` into `dir/<id>.json` (verifying its share code first).
pub fn save_preset_in(dir: &Path, preset: &WorkflowPreset) -> Result<PathBuf, PresetError> {
    let graph = preset.decode_graph()?;
    fs::create_dir_all(dir)?;
    let mut normalized = preset.clone();
    normalized.id = slugify_preset_id(if preset.id.trim().is_empty() {
        &preset.name
    } else {
        &preset.id
    });
    normalized.node_count = graph.nodes.len();
    let path = preset_file_path(dir, &normalized.id)?;
    let body = serde_json::to_string_pretty(&normalized)
        .map_err(|e| PresetError::Io(format!("Failed to serialize preset: {e}")))?;
    fs::write(&path, body)?;
    Ok(path)
}

/// Deletes a preset by id from `dir`.
pub fn delete_preset_in(dir: &Path, id: &str) -> Result<(), PresetError> {
    let path = preset_file_path(dir, id)?;
    if !path.is_file() {
        return Err(PresetError::NotFound(format!(
            "No preset `{id}` in `{}`",
            dir.display()
        )));
    }
    fs::remove_file(&path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::ops::{AddObject, ConnectSockets, ImportSharedNodes, NewObject, OpResult};
    use duckx_core::{NodeKind, NodePayload, Session, SocketKey, Transform2D, Vec2};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx_presets_test_{label}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saves_lists_reloads_and_reimports_node_workflow_preset() {
        let dir = unique_temp_dir("roundtrip");
        let mut session = Session::new(Vec2::new(1280.0, 720.0));
        let OpResult::Done(inv) = session.exec(AddObject {
            name: "Invert".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::Invert)),
            transform: Transform2D {
                translation: Vec2::new(100.0, 120.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add invert");
        };
        let OpResult::Done(out) = session.exec(AddObject {
            name: "Final Out".into(),
            object: NewObject::Node(NodePayload::new(NodeKind::ImageOutput)),
            transform: Transform2D {
                translation: Vec2::new(420.0, 120.0),
                ..Transform2D::IDENTITY
            },
            parent: None,
        }) else {
            panic!("add output");
        };
        let _ = session.exec(ConnectSockets {
            from_object: inv,
            from_socket: SocketKey::IMAGE,
            to_object: out,
            to_socket: SocketKey::IMAGE,
        });

        let preset = create_preset_from_document(
            session.document(),
            &[inv, out],
            "Invert Pipeline",
            "Inverts input image into an output sink",
            Some("upscale".into()),
        )
        .expect("create preset");
        assert_eq!(preset.id, "invert-pipeline");
        assert_eq!(preset.node_count, 2);

        save_preset_in(&dir, &preset).expect("save preset");
        let listed = list_presets_in(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].tool_id.as_deref(), Some("upscale"));

        let loaded = load_preset_in(&dir, "invert-pipeline").expect("load preset");
        let graph = loaded.decode_graph().expect("decode graph");

        let mut target = Session::new(Vec2::new(1280.0, 720.0));
        let OpResult::Done(inserted) = target.exec(ImportSharedNodes {
            graph,
            anchor_center: Vec2::new(300.0, 200.0),
        }) else {
            panic!("import preset into target doc");
        };
        assert_eq!(inserted.len(), 2);
        assert_eq!(target.document().iter_connections().count(), 1);

        delete_preset_in(&dir, "invert-pipeline").expect("delete preset");
        assert!(list_presets_in(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
