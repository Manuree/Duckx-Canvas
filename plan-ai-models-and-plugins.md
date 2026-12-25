# Plan: Duckx Canvas AI Models, Switchable Tool Backends & Comfy-Style Python Plugin Nodes

> [!IMPORTANT]
> **North-Star Architecture Principle:** Duckx Canvas treats AI models and processing engines as **composable, switchable backends** shared by both one-click canvas tools (Extract Text / OCR, Translate, future Remove BG / Upscale / Inpaint) and the **Node System** (`NodeKind::Custom`). Users can start zero-config with native Rust engines (`ocrs`), switch to any local/cloud LLM/VLM provider (`Bionic LMStudio`, `Ollama`, `OpenAI-compatible`, `OpenRouter`), and ultimately drop model weights (`.safetensors`, `.onnx`, `.gguf`) into `models/<category>/` and wire ComfyUI-style **Python Plugin Nodes** directly on the canvas.

---

## Dependency Overview

```mermaid
flowchart LR
    S1["Stage 1: Model Registry, ModelTarget Routing, Multimodal Vision & Switchable OCR"] --> S2["Stage 2: Node Schema Extensions (ModelFile Param & Handle Socket)"]
    S1 --> S3["Stage 3: Python Plugin Runtime & Out-of-Process Worker"]
    S2 --> S4["Stage 4: Comfy-Style AI Node Execution & Content-Addressed Cache"]
    S3 --> S4
    S4 --> S5["Stage 5: Unified Model Manager UI & Workflow Tool Presets"]
```

---

## Stage 1 — Model Registry, Unified `ModelTarget` Routing & Switchable OCR *(Done)*

**Goal:** Establish the on-disk model layout, unified tool-to-model routing schema, multimodal HTTP AI client, and switchable OCR (Local `ocrs` ↔ AI Vision) across `duckx-services`, `duckx-app-desktop`, and `duckx-cli`.

- [x] **1.1 Categorized Model Store & Registry (`crates/duckx-services/src/models.rs`)**
  - Standardize `AppPaths::models_dir()` into category subdirectories: `ocr/`, `checkpoints/`, `loras/`, `upscale/`, `vlm/`, `embeddings/`, `custom/`.
  - Support ComfyUI-style `extra_model_paths` per category (configured in `ai_providers.json`) so users can point directly to existing model folders without copying gigabytes of weights.
  - Provide `ModelCategory`, `LocalModelEntry`, and `ModelRegistry::scan(...)` recognizing `.safetensors`, `.onnx`, `.gguf`, `.rten`, `.pt`, `.pth`, `.bin`, `.ckpt`.
  - Keep backward-compatible lookup for legacy root `models/text-detection.rten` and `models/text-recognition.rten` while defaulting new downloads to `models/ocr/ocrs/`.
- [x] **1.2 Unified Tool-to-Model Routing (`crates/duckx-services/src/ai/config.rs`)**
  - Add `ModelTarget` (`Native { engine, model }`, `Provider { provider_id, model }`, `LocalFile { category, path }`) and `AiConfig::tool_models: BTreeMap<String, ModelTarget>` + `extra_model_paths: BTreeMap<String, Vec<String>>`.
  - Add `AiConfig::resolve_provider(provider_id: Option<&str>) -> AiConfig` so any tool can target a specific built-in or named provider without mutating the user's global active provider.
  - Keep `rename_named` / `delete_named` updating/cleaning references across both `translate.model_by_provider` and `tool_models`.
- [x] **1.3 Multimodal Vision Client (`crates/duckx-services/src/ai/client.rs`)**
  - Add pure-Rust base64 encoding + image MIME detection (PNG, JPEG, WebP, GIF) with zero new crate dependencies.
  - Add `ImageInput` and `complete_vision_with_options(...)` supporting both OpenAI-compatible `image_url` data URIs (`LmStudio`, `OpenaiCompatible`, `OpenRouter`) and native Ollama `/api/chat` `images` array.
- [x] **1.4 Switchable OCR Capability (`crates/duckx-services/src/ocr.rs`)**
  - Add `OcrOutputMode` (`PlainText`, `Markdown`), `OcrOptions`, `OcrOutcome`, and `run_ocr_with_options(...)` dispatching across `Native("ocrs")`, `Provider` (AI Vision), and returning a clear diagnostic for `LocalFile` until Stage 3 lands.
  - Preserve `run_ocr_blocking(&[u8])` as the default backward-compatible entry point.
- [x] **1.5 Desktop Extract Text Switcher & `TaskManager` Integration (`crates/duckx-app-desktop`)**
  - Add `Extract Text` modal (matching `Translate Text` UX & `DESIGN.md` Nested Curves) allowing users to switch between **Built-in Local (`ocrs`)** and **AI Vision** (pick any Provider + Model + custom model ID + Refresh probe + Output Mode + AI Settings shortcut).
  - Track extraction jobs in `TaskManager` (`TaskKind::AiRequest`) with cancellation support and tooltip reflecting the active OCR backend.
- [x] **1.6 Headless CLI & Skill Parity (`crates/duckx-cli`, `.agents/skills/duckx-headless/SKILL.md`)**
  - Extend `duckx-cli ocr <image-path>` with `--engine <auto|ocrs|ai>`, `--provider <id>`, `--model <id>`, `--mode <plain|markdown>`, `--prompt <text>`, and structured `--json` metadata.
  - Add `duckx-cli models [--category <cat>] [--json]` to inspect discovered local models.
  - Keep `--no-default-features` compiling cleanly.

**Exit:** `cargo test -p duckx-services`, `cargo test -p duckx-cli` (default & `--no-default-features`), `cargo clippy`, and desktop build all pass; users can switch Extract Text between Local `ocrs` and any AI Vision provider/model in both GUI and CLI. *(Met)*

---

## Stage 2 — Node Schema Extensions for Model Files & Opaque Handles (`duckx-core` + `gpui-duckx-desktop` + `duckx-cli`) *(Done)*

**Goal:** Enable `.duckx` v3 node graphs to reference local model files and pass opaque runtime handles (weights, tokenizers, latents) between nodes without storing tensors in `duckx-core`.

- [x] **2.1 Model File Parameter (`CustomParamKind::ModelFile`)**
  - Add `CustomParamKind::ModelFile { category: String, extensions: Vec<String> }` to `crates/duckx-core/src/data/node_payload.rs`.
  - Render as a searchable `Dropdown` populated from a cached `ModelRegistry` on `Editor.ai` in `crates/duckx-app-desktop/src/editor/nodes_ui/card_params_b.rs` with missing-file warning badge and quick folder refresh.
- [x] **2.2 Typed Opaque Handle Sockets (`SocketType::Handle`)**
  - Extend `SocketType` (`crates/duckx-core/src/data/nodes.rs`) with `SocketType::Handle`, interned `Copy` `HandleTag` (`MODEL`, `CLIP`, `VAE`, `CONDITIONING`, `LATENT`, `CONTROL_NET`, `OCR_ENGINE`, plus arbitrary normalized custom tags), and `SocketDef::handle_tag` + `SocketTypeUi::Handle` in `gpui-duckx-desktop`.
  - Enforce tag compatibility during `connect_by_keys` / `wire_splice` (including propagation through `Reroute` hubs) and round-trip cleanly in `.duckx` v3 `graph/nodes.json` + `graph/wires.json` and share codes (`WireSocketTypeV1::Handle`).
- [x] **2.3 Core Built-in / Schema Descriptors & CLI Commands**
  - Support `add_custom_node` / `set_node_param` / `sockets` (`handle_tag`) for `ModelFile` params and tagged `Handle` sockets in `duckx-core::schema`, `duckx-core::command`, and `duckx-cli`, with headless skill & gpui-duckx skill kept in sync.

**Exit:** A `.duckx` v3 document can store, validate, render, and wire custom nodes with `ModelFile` dropdowns and typed `Handle` sockets end-to-end. *(Met)*

---

## Stage 3 — Python Plugin Runtime & Out-of-Process Worker (`duckx-services::plugins`) *(Done)*

**Goal:** Run ComfyUI-style Python plugins and PyTorch/Diffusers/ONNX models safely in an isolated sidecar worker with Blender Add-on ergonomics (`duckx_info`, single `.py` / `.zip` / folder install, `import duckx`, `register()` / `unregister()`).

- [x] **3.1 Blender-Style Add-on Manifest & Discovery (`AppPaths::plugins_dir()`, `crates/duckx-services/src/plugins/manifest.rs`)**
  - Support both declarative `plugin.json` packages and zero-boilerplate single-file `.py` add-ons declaring `duckx_info = { ... }` (plus optional `register()` / `unregister()` hooks and `requirements.txt`).
  - Provide Blender-style `install_plugin_from_path` (`.py`, `.zip` with automatic single-root unwrapping & Zip Slip guard, or folder), `remove_plugin`, and persistent `plugins_config.json` enable/disable toggles.
  - Map discovered `PluginNodeSchema` directly into `CustomNodeData` templates in Desktop Place Search (`Shift+A`).
- [x] **3.2 Managed Python Runtime, Auto-Injected `import duckx` SDK & Sidecar IPC (`crates/duckx-services/src/plugins/worker.rs`)**
  - Embed zero-dependency `duckx` Python SDK (`@duckx.node`, `@duckx.tool`, `duckx.ModelFile`, `duckx.HandleIn`/`HandleOut`, `ctx.progress`, `ctx.preview`, `ctx.check_cancelled`, `ctx.resolve_model`) and `duckx_worker.py` materialized automatically into `AppPaths::python_runtime_dir()`.
  - Communicate over authenticated loopback HTTP (`127.0.0.1:0` + per-session bearer token) with NDJSON streaming events, cooperative cancellation (`POST /v1/cancel`), and parent-PID watchdog thread.
- [x] **3.3 Worker Model & VRAM Lifecycle Manager + CLI Parity**
  - Built-in thread-safe LRU `ModelCache` (`ctx.load_cached(...)`) + typed `HandleStore` (`ctx.put_handle` / `ctx.get_handle`) with automatic eviction, `torch.cuda.empty_cache()` / `torch.mps.empty_cache()` cleanup, and explicit `GET /v1/models/loaded` + `POST /v1/models/unload`.
  - Wire `ModelTarget::LocalFile` OCR to `@duckx.tool("ocr")` add-ons and expose `duckx-cli plugins <list|install|enable|disable|remove|check|run>` with `--no-default-features` parity.

**Exit:** A single-file or `.zip` Blender-style Python add-on installs cleanly, loads local weights from `models/<category>/`, passes typed `MODEL` handles in worker memory, streams progress & honors cancellation, evicts via LRU / explicit unload, and runs across `duckx-services`, Desktop `Shift+A`, and `duckx-cli`. *(Met)*

---

## Stage 4 — Comfy-Style AI Node Graph Execution & Content-Addressed Caching (`duckx-render` + `duckx-app-desktop` + `duckx-cli`) *(Done)*

**Goal:** Execute mixed native Rust + AI Provider + Python Plugin node graphs seamlessly in `NodeEvalEngine` with ComfyUI-style incremental caching.

- [x] **4.1 Hybrid Subgraph Execution**
  - Upgraded `NodeEvalEngine` (`crates/duckx-render/src/node_eval.rs`) with `CustomSocketValue` (`Image`, `Handle`, `Text`, `Number`, `Bool`, `Json`), `Handle` & `Custom → Custom` upstream topological traversal, and `CustomNodeExecutor::evaluate_hybrid`.
  - Added lazy, crash-recovering `SharedPythonWorker` (`crates/duckx-services/src/plugins/manager.rs`) and wired `PythonNodeExecutor` into both Desktop `NodeEvalEngine` and headless `duckx-cli render-node` (`--plugins-dir`, `--models-dir`) so consecutive Python nodes pass `MODEL`/`CLIP`/`VAE`/`LATENT` handles directly in worker memory before feeding images into native Rust nodes (`Levels`, `Invert`, `Blur`, `ImageOutput`).
- [x] **4.2 Content-Addressed Node Output Cache**
  - Added `CustomCacheKey { type_id, input_fp, params_fp, model_fp }` in `NodeImageCache` with `CustomNodeExecutor::model_fingerprint(category, path)` hashing `(size, mtime_nanos)` of referenced `ModelFile` weights, so editing downstream nodes gets instant cache hits on upstream `Load Model` nodes while replacing weight files on disk invalidates the cache cleanly.
- [x] **4.3 Live Previews & Non-Destructive Outputs**
  - Streamed per-node `WorkerEvent::Progress` callbacks directly into `NodeEvalEvent::Progress` so `NodeCard` and `ImageOutput` sink nodes display live step progress during Python addon evaluation.

**Exit:** Multi-node AI pipelines (`Python Load Palette` —`MODEL`→ `Python Render Swatch` —`IMAGE`→ `Duckx Invert` → `Image Output`) execute incrementally with live progress, content-addressed cache hits, and end-to-end headless & desktop parity. *(Met)*

---

## Stage 5 — Unified Model Manager UI & Workflow Tool Presets *(Done)*

**Goal:** Give users one cohesive UI to manage models, plugins, and default tool bindings across the entire application.

- [x] **5.1 Settings → Models & Add-ons Tab (`gpui-duckx-desktop` + `duckx-app-desktop`)**
  - Added core-agnostic `ModelsPluginsPanel` (`SettingsTab::ModelsPlugins`, `"Models & Add-ons"`) with 3 sections (`Models & VRAM`, `Add-ons`, `Tools & Presets`), Storybook check, and `.agents/skills/gpui-duckx/` lockstep updates.
  - Browse local models by category + search + total disk usage, safe local-only deletion (never deletes shared external files), ComfyUI-style `extra_model_paths` list/add/browse/remove, live Python worker status, loaded VRAM model list, and **Unload All VRAM**.
  - Blender-style Add-ons management: native disk installer (`.py` / `.zip` / folder), per-addon enable/disable switch, uninstall, Reload All, Python executable path + Browse, LRU warm-model limit, and live Check Python probe.
- [x] **5.2 Central Tool Routing & Workflow Tool Presets (`duckx-services::presets` + Desktop + `duckx-cli`)**
  - Added `AppPaths::presets_dir()`, `ModelTarget::WorkflowPreset`, and `duckx_services::presets::WorkflowPreset` capturing any Rust + Python AI node subgraph (via verified `duckx_core::share` codes) with optional tool binding hint.
  - Configured default `ModelTarget` per tool (`Extract Text`, `Translate`, `Upscale`, `Remove Background`) in Settings → Models & Add-ons → Tools & Presets.
  - Save selected canvas nodes as reusable Workflow Presets, stamp presets onto canvas in 1 undo step from Settings or `Shift+A` Place Search, and manage headlessly via `duckx-cli presets <list|save|apply|remove>` (works in both default and `--no-default-features`).

**Exit:** Users can install a model or plugin, assign it to any tool or node, save/reuse node workflows as presets, and switch backends seamlessly with zero config-file hand-editing. *(Met)*
