//! Import / Export format plugin helpers (`duckx.Importer` / `duckx.Exporter`, Task 10).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::manager::SharedPythonWorker;
use super::manifest::{PluginError, PluginExporterSchema, PluginImporterSchema};
use super::worker::{PythonWorker, WorkerEvent};

/// Parsed output of running a `duckx.Importer`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPluginResult {
    pub commands: Vec<serde_json::Value>,
    pub image_bytes: Option<Vec<u8>>,
    pub svg_bytes: Option<Vec<u8>>,
    pub name: Option<String>,
    pub outputs: serde_json::Value,
}

/// Finds the first enabled importer matching `path`'s extension.
pub fn find_importer_for_path<'a>(
    importers: &'a [PluginImporterSchema],
    path: &Path,
) -> Option<&'a PluginImporterSchema> {
    let ext = path.extension()?.to_str()?;
    importers.iter().find(|i| i.matches_extension(ext))
}

/// Finds the first enabled exporter matching `path`'s extension.
pub fn find_exporter_for_path<'a>(
    exporters: &'a [PluginExporterSchema],
    path: &Path,
) -> Option<&'a PluginExporterSchema> {
    let ext = path.extension()?.to_str()?;
    exporters.iter().find(|e| e.matches_extension(ext))
}

fn parse_import_result(
    outputs: serde_json::Value,
    commands: Vec<serde_json::Value>,
) -> Result<ImportPluginResult, PluginError> {
    let mut image_bytes = None;
    let mut svg_bytes = None;
    let name = outputs
        .get("name")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    if let Some(svg) = outputs.get("svg").and_then(|v| v.as_str()) {
        if svg.trim_start().starts_with('<') {
            svg_bytes = Some(svg.as_bytes().to_vec());
        }
    } else if let Some(svg_path) = outputs.get("svg_path").and_then(|v| v.as_str()) {
        let p = Path::new(svg_path);
        if p.is_file() {
            svg_bytes = Some(
                std::fs::read(p)
                    .map_err(|e| PluginError::Io(format!("Failed reading importer SVG: {e}")))?,
            );
        }
    }

    if let Some(img_path) = outputs
        .get("image")
        .or_else(|| outputs.get("image_path"))
        .and_then(|v| v.as_str())
    {
        let p = Path::new(img_path);
        if p.is_file() {
            image_bytes = Some(
                std::fs::read(p)
                    .map_err(|e| PluginError::Io(format!("Failed reading importer image: {e}")))?,
            );
        }
    }

    Ok(ImportPluginResult {
        commands,
        image_bytes,
        svg_bytes,
        name,
        outputs,
    })
}

/// Runs a `duckx.Importer` on a [`SharedPythonWorker`].
#[allow(clippy::too_many_arguments)]
pub fn run_importer(
    worker: &SharedPythonWorker,
    importer_id: &str,
    file_path: &Path,
    doc_snapshot: serde_json::Value,
    params: serde_json::Value,
    cancel: Option<Arc<AtomicBool>>,
    on_event: impl FnMut(WorkerEvent),
) -> Result<ImportPluginResult, PluginError> {
    let inputs = serde_json::json!({ "path": file_path.display().to_string() });
    let res = worker.execute_with_doc(
        "importer",
        importer_id,
        inputs,
        params,
        Some(doc_snapshot),
        cancel,
        on_event,
    )?;
    parse_import_result(res.outputs, res.commands)
}

/// Runs a `duckx.Importer` on a direct [`PythonWorker`] (used by CLI).
#[allow(clippy::too_many_arguments)]
pub fn run_importer_direct(
    worker: &PythonWorker,
    importer_id: &str,
    file_path: &Path,
    doc_snapshot: serde_json::Value,
    params: serde_json::Value,
    cancel: Option<Arc<AtomicBool>>,
    on_event: impl FnMut(WorkerEvent),
) -> Result<ImportPluginResult, PluginError> {
    let inputs = serde_json::json!({ "path": file_path.display().to_string() });
    let res = worker.execute_with_doc(
        "importer",
        importer_id,
        inputs,
        params,
        Some(doc_snapshot),
        cancel,
        on_event,
    )?;
    parse_import_result(res.outputs, res.commands)
}

/// Runs a `duckx.Exporter` on a [`SharedPythonWorker`].
#[allow(clippy::too_many_arguments)]
pub fn run_exporter(
    worker: &SharedPythonWorker,
    exporter_id: &str,
    out_path: &Path,
    doc_snapshot: serde_json::Value,
    rendered_png_path: Option<&Path>,
    params: serde_json::Value,
    cancel: Option<Arc<AtomicBool>>,
    on_event: impl FnMut(WorkerEvent),
) -> Result<serde_json::Value, PluginError> {
    let mut inputs = serde_json::Map::new();
    inputs.insert(
        "out_path".to_string(),
        serde_json::json!(out_path.display().to_string()),
    );
    if let Some(img) = rendered_png_path {
        inputs.insert(
            "image_path".to_string(),
            serde_json::json!(img.display().to_string()),
        );
    }
    let res = worker.execute_with_doc(
        "exporter",
        exporter_id,
        serde_json::Value::Object(inputs),
        params,
        Some(doc_snapshot),
        cancel,
        on_event,
    )?;
    Ok(res.outputs)
}

/// Runs a `duckx.Exporter` on a direct [`PythonWorker`] (used by CLI).
#[allow(clippy::too_many_arguments)]
pub fn run_exporter_direct(
    worker: &PythonWorker,
    exporter_id: &str,
    out_path: &Path,
    doc_snapshot: serde_json::Value,
    rendered_png_path: Option<&Path>,
    params: serde_json::Value,
    cancel: Option<Arc<AtomicBool>>,
    on_event: impl FnMut(WorkerEvent),
) -> Result<serde_json::Value, PluginError> {
    let mut inputs = serde_json::Map::new();
    inputs.insert(
        "out_path".to_string(),
        serde_json::json!(out_path.display().to_string()),
    );
    if let Some(img) = rendered_png_path {
        inputs.insert(
            "image_path".to_string(),
            serde_json::json!(img.display().to_string()),
        );
    }
    let res = worker.execute_with_doc(
        "exporter",
        exporter_id,
        serde_json::Value::Object(inputs),
        params,
        Some(doc_snapshot),
        cancel,
        on_event,
    )?;
    Ok(res.outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxtxt_importer_and_exporter_round_trip() {
        let Ok(interp) = crate::plugins::detect_python(None) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("duckx-io-plugin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugins_dir = dir.join("plugins");
        let runtime_dir = dir.join("runtime");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::write(
            plugins_dir.join("dxtxt_io.py"),
            r#"
import duckx
from pathlib import Path

duckx_info = {"id": "test.dxtxt_io", "name": "DXTXT IO", "version": (1, 0, 0)}

class DxtxtImporter(duckx.Importer):
    id = "test.dxtxt_import"
    title = "DXTXT Importer"
    extensions = ("dxtxt",)

    def import_file(self, ctx: duckx.Context, path: str):
        text = Path(path).read_text(encoding="utf-8").strip()
        ctx.add_text(text, name="ImportedDxtxt")
        return {"imported_chars": len(text)}

class DxtxtExporter(duckx.Exporter):
    id = "test.dxtxt_export"
    title = "DXTXT Exporter"
    extensions = ("dxtxt",)

    def export_file(self, ctx: duckx.Context, out_path: str, image_path=None):
        lines = [item.get("name", "") for item in ctx.doc.items]
        Path(out_path).write_text("\n".join(lines), encoding="utf-8")
        return {"exported_count": len(lines)}

def main(addon: duckx.Addon):
    addon.add(DxtxtImporter, DxtxtExporter)
"#,
        )
        .unwrap();

        let src_file = dir.join("hello.dxtxt");
        std::fs::write(&src_file, "Hello Format Plugin").unwrap();
        let out_file = dir.join("exported.dxtxt");

        let cfg = crate::plugins::PluginConfig::default();
        let plugins = crate::plugins::discover_plugins(&plugins_dir, &cfg);
        let mut worker =
            PythonWorker::start_with_dirs(&interp, &runtime_dir, &models_dir, 1).unwrap();
        let sync = worker
            .sync_plugins(&plugins, &models_dir, &std::collections::BTreeMap::new(), 1)
            .unwrap();
        assert!(sync.errors.is_empty(), "errors: {:?}", sync.errors);
        assert_eq!(sync.importers.len(), 1);
        assert_eq!(sync.exporters.len(), 1);
        assert!(find_importer_for_path(&sync.importers, &src_file).is_some());
        assert!(find_exporter_for_path(&sync.exporters, &out_file).is_some());

        let mut session = duckx_core::Session::new(duckx_core::Vec2::new(800.0, 600.0));
        let snap = duckx_core::build_session_snapshot(&session, true);
        let imp = run_importer_direct(
            &worker,
            "test.dxtxt_import",
            &src_file,
            snap,
            serde_json::json!({}),
            None,
            |_| {},
        )
        .unwrap();
        assert_eq!(imp.commands.len(), 1);
        let cmds: Vec<duckx_core::Command> = imp
            .commands
            .into_iter()
            .map(|c| serde_json::from_value(c).unwrap())
            .collect();
        session
            .dispatch_batch_atomic_with_policy(cmds, None, &duckx_core::FsPolicy::Disabled)
            .unwrap();

        let snap2 = duckx_core::build_session_snapshot(&session, true);
        let exp = run_exporter_direct(
            &worker,
            "test.dxtxt_export",
            &out_file,
            snap2,
            None,
            serde_json::json!({}),
            None,
            |_| {},
        )
        .unwrap();
        worker.shutdown();

        assert_eq!(exp["exported_count"], 1);
        assert_eq!(
            std::fs::read_to_string(&out_file).unwrap(),
            "ImportedDxtxt"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
