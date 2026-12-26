//! Bridges `duckx_render::CustomNodeExecutor` to `duckx_services::plugins::SharedPythonWorker`.
//!
//! Exchanges large image buffers via temporary PNG/TIFF files so JSON IPC stays small and fast,
//! passes opaque `SocketType::Handle` IDs (`MODEL`, `CLIP`, `VAE`, `LATENT`) directly in worker
//! memory, forwards live `WorkerEvent::Progress` updates onto `NodeCard` / `ImageOutput`, and
//! exposes `ModelFile` disk fingerprints for content-addressed incremental caching.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use duckx_core::{SocketDir, SocketKey, SocketType};
use duckx_render::{
    CustomNodeEvalInput, CustomNodeExecutor, CustomSocketValue, DecodedImage, decode_image_bytes,
    encode_decoded_asset,
};
use duckx_services::plugins::{SharedPythonWorker, WorkerEvent};

pub(crate) struct PythonNodeExecutor {
    worker: Arc<SharedPythonWorker>,
}

impl PythonNodeExecutor {
    pub(crate) fn new(worker: Arc<SharedPythonWorker>) -> Self {
        Self { worker }
    }
}

impl CustomNodeExecutor for PythonNodeExecutor {
    fn evaluate(
        &self,
        input: CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(SocketKey, Arc<DecodedImage>)>, String> {
        let vals = self.evaluate_hybrid(input)?;
        Ok(vals
            .into_iter()
            .filter_map(|(k, v)| match v {
                CustomSocketValue::Image(img) => Some((k, img)),
                _ => None,
            })
            .collect())
    }

    fn evaluate_hybrid(
        &self,
        input: CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
        let mut temp_files: Vec<PathBuf> = Vec::new();
        let mut json_inputs = serde_json::Map::new();

        for (sock, val) in input.values {
            let key = sock.as_str().to_string();
            match val {
                CustomSocketValue::Image(img) => {
                    let bytes = encode_decoded_asset(img)?;
                    let ext = if img.extra_channels.is_empty() {
                        "png"
                    } else {
                        "tif"
                    };
                    let tmp = unique_temp_path(&key, ext);
                    std::fs::write(&tmp, bytes)
                        .map_err(|e| format!("Failed writing plugin input image: {e}"))?;
                    json_inputs.insert(key, serde_json::json!(tmp.display().to_string()));
                    temp_files.push(tmp);
                }
                CustomSocketValue::Handle(id) => {
                    json_inputs.insert(key, serde_json::json!(id));
                }
                CustomSocketValue::Text(s) => {
                    json_inputs.insert(key, serde_json::json!(s));
                }
                CustomSocketValue::Number(n) => {
                    json_inputs.insert(key, serde_json::json!(n));
                }
                CustomSocketValue::Bool(b) => {
                    json_inputs.insert(key, serde_json::json!(b));
                }
                CustomSocketValue::Json(v) => {
                    json_inputs.insert(key, v.clone());
                }
            }
        }

        let cancel_arc = Arc::new(AtomicBool::new(input.cancel.load(Ordering::Relaxed)));
        let done_arc = Arc::new(AtomicBool::new(false));
        let ext_cancel = input.cancel;
        let progress_cb = input.progress;
        let preview_cb = input.preview;
        let log_cb = input.log;

        let exec_res = std::thread::scope(|s| {
            let watch_cancel = Arc::clone(&cancel_arc);
            let watch_done = Arc::clone(&done_arc);
            s.spawn(move || {
                while !watch_done.load(Ordering::Relaxed) {
                    if ext_cancel.load(Ordering::Relaxed) {
                        watch_cancel.store(true, Ordering::Relaxed);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
            });

            let res = self.worker.execute_node(
                &input.data.type_id,
                serde_json::Value::Object(json_inputs),
                input.data.params.clone(),
                Some(cancel_arc),
                |ev| match ev {
                    WorkerEvent::Progress { progress, stage } => {
                        if let Some(cb) = progress_cb {
                            cb(progress, &stage);
                        }
                    }
                    WorkerEvent::Preview { path } => {
                        if let Some(cb) = preview_cb
                            && let Ok(bytes) = std::fs::read(&path)
                            && let Ok(decoded) = decode_image_bytes(&bytes)
                        {
                            cb(&decoded);
                        }
                    }
                    WorkerEvent::Log { message } => {
                        if let Some(cb) = log_cb {
                            cb(&message);
                        }
                    }
                },
            );
            done_arc.store(true, Ordering::Relaxed);
            res
        });

        for tmp in temp_files {
            let _ = std::fs::remove_file(tmp);
        }

        let raw_outputs = exec_res.map_err(|e| e.to_string())?;
        decode_worker_outputs(&input.data.sockets, &raw_outputs)
    }

    fn model_fingerprint(&self, category: &str, relative_path: &str) -> Option<u64> {
        self.worker.model_file_fingerprint(category, relative_path)
    }

    fn runtime_epoch(&self) -> u64 {
        self.worker.runtime_epoch()
    }
}

fn decode_worker_outputs(
    sockets: &[duckx_core::SocketDef],
    raw: &serde_json::Value,
) -> Result<Vec<(SocketKey, CustomSocketValue)>, String> {
    let Some(obj) = raw.as_object() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for def in sockets.iter().filter(|d| d.dir == SocketDir::Out) {
        let Some(val) = obj.get(def.key.as_str()) else {
            continue;
        };
        let converted = match def.ty {
            SocketType::Image => {
                let path_str = val.as_str().ok_or_else(|| {
                    format!(
                        "Plugin image output `{}` must be a file path string",
                        def.key.as_str()
                    )
                })?;
                let bytes = std::fs::read(path_str).map_err(|e| {
                    format!("Failed reading plugin output image `{path_str}`: {e}")
                })?;
                let decoded = decode_image_bytes(&bytes)
                    .map_err(|e| format!("Failed decoding plugin output image `{path_str}`: {e}"))?;
                CustomSocketValue::Image(Arc::new(decoded))
            }
            SocketType::Handle => {
                let handle_id = val.as_str().ok_or_else(|| {
                    format!(
                        "Plugin handle output `{}` must be an opaque handle ID string",
                        def.key.as_str()
                    )
                })?;
                CustomSocketValue::Handle(handle_id.to_string())
            }
            SocketType::Text => CustomSocketValue::Text(
                val.as_str()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| val.to_string()),
            ),
            SocketType::Number => {
                let n = val.as_f64().unwrap_or(0.0) as f32;
                CustomSocketValue::Number(n)
            }
            SocketType::Bool => CustomSocketValue::Bool(val.as_bool().unwrap_or(false)),
            _ => CustomSocketValue::Json(val.clone()),
        };
        out.push((def.key, converted));
    }
    Ok(out)
}

fn unique_temp_path(socket_key: &str, ext: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "duckx-node-in-{}-{socket_key}-{nanos}.{ext}",
        std::process::id()
    ))
}
