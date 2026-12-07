# Plan: Duckx Canvas SVG Vector System — Stage 5 (Vector Nodes)

> [!NOTE]
> **Status:** **Stages 1–4 are complete and verified** (Vector Core & Compound Paths, `duckx-pathops` Pathfinder & Boolean Operations, Snapping & Smart Guides, Persistent `Payload::Group`s, plus Text-to-Vector Outline). Only **Stage 5 (Non-Destructive Vector Node System)** remains open in this plan.

> [!IMPORTANT]
> **North-Star Architecture Principle:** Duckx Canvas's vector system is designed for **non-destructive node-based vector dataflow** (Geometry Nodes style, where pure `Arc<PathData>` geometry flows through wires and can be reused across multiple branches) — **not** an Illustrator-style Appearance layer stack. Every operation added in Stages 2–4 MUST keep its geometry logic pure (`PathData -> PathData`, style-free, headless) so Stage 5 Vector Nodes reuse it directly with zero rewrite.

---

## 0. Completed Foundation (Stages 1–4 Recap)

Everything below is already implemented and tested in the workspace and serves as the direct foundation for Stage 5:

- **Stage 1 — Vector Core & Compound Paths (`crates/duckx-geom`, `duckx-core`, `duckx-render`):** Pure `f64` geometry on `kurbo` (`#![forbid(unsafe_code)]`), multi-contour `VectorPath` backed by `PathData`, hole-aware hit-testing & tight bounds (`ParamCurveExtrema`), curve-aware `round_corners`, `PathGeometryCache`, `svg_to_vector` / `vector_paths_to_svg`, `MakeCompoundPath` / `ReleaseCompoundPath`, `SetPathFillRule`, `ConvertSvgToPaths`, and Text-to-Vector Outline (`crates/duckx-render/src/text_outline.rs`).
- **Stage 2 — Pathfinder & Boolean Operations (`crates/duckx-pathops`):** Pure `PathData -> PathData` boolean engine (`linesweeper` curve-preserving N-ary sweep with `i_overlay` + `kurbo::fit_to_bezpath_opt` polygon-snapping fallback), supporting **Unite**, **Subtract**, **Intersect**, **Exclude**, **Divide**, **Trim**, **Merge**, **Crop**, and **Outline Stroke** via `PathfinderApply` (single undo step, group expansion) and `ObjectBar` / context-menu UI.
- **Stage 3 — Snapping & Smart Guides (`crates/duckx-app-desktop/src/editor/snap.rs`):** Gesture-start `SnapTargets` spatial/sorted index (`x_lines`, `y_lines`, `anchors`, `segments`), tight-bounds edge/center/anchor/grid snapping across Move, Scale, `BoxDraft`, Pen, and Path Edit, plus `Alt` snap bypass and themed smart-guide overlays.
- **Stage 4 — Persistent Groups (`Payload::Group`):** Multi-object `Group` container via `Object.parent`, `GroupObjects` (`Ctrl+G`) / `UngroupObjects` (`Ctrl+Shift+G`), recursive transforms & Pathfinder expansion, double-click group isolation editing, and Clipping Mask groups (`Make` / `Release Clipping Mask`).

---

## Dependency Overview

```mermaid
flowchart LR
    S1["Stage 1: Vector Core & Holes (Done)"] --> S2["Stage 2: Pathfinder / Boolean (Done)"]
    S1 --> S3["Stage 3: Snapping & Smart Guides (Done)"]
    S1 --> S4["Stage 4: Multi-Object Groups (Done)"]
    S4 --> S2B["Pathfinder Group Expansion (Done)"]
    S2 --> S5["Stage 5: Non-Destructive Vector Nodes (Next)"]
    S3 --> S5
```

---

## Stage 2 — Pathfinder & Boolean Operations (`crates/duckx-pathops`) — *Done*

Implemented in `crates/duckx-pathops` (`#![forbid(unsafe_code)]`), `crates/duckx-core/src/ops/path.rs`, and `crates/duckx-app-desktop` (`ObjectBar` + context menu):
- Curve-preserving `linesweeper` sweep (`sweep.rs`) with `i_overlay` fallback (`overlay.rs`) and `tidy.rs` cleanup.
- Full Core + Extras set: **Unite**, **Subtract**, **Intersect**, **Exclude**, **Divide**, **Trim**, **Merge**, **Crop**, and **Outline Stroke**.
- Single-step undo via `CommittedEdit::Pathfinder` (`replace_objects_with_paths`) and `.duckx` / `THIRD_PARTY_NOTICES.md` registration.

---

## Stage 3 — Snapping & Smart Guides — *Done*

Implemented in `crates/duckx-geom/src/snap.rs`, `crates/duckx-core/src/snap_source.rs`, and `crates/duckx-app-desktop/src/editor/snap.rs`:
- Snapshot-at-gesture-start `SnapTargets` with $O(\log N)$ `partition_point` queries over tight bounds and path anchors.
- Wired into Move, Scale, `BoxDraft`, Pen, and Path Edit with `Alt` bypass and stage-overlay Smart Guides.

---

## Stage 4 — Multi-Object Persistent Groups (`Payload::Group`) — *Done*

Implemented in `crates/duckx-core/src/data/group.rs`, `crates/duckx-core/src/ops/group.rs`, and `crates/duckx-app-desktop`:
- Persistent `Payload::Group` reusing `Object.parent` membership, `GroupObjects` / `UngroupObjects` (`Ctrl+G` / `Ctrl+Shift+G`), double-click group isolation, recursive `PathfinderApply` expansion, and Clipping Mask support.

---

## Stage 5 — Non-Destructive Vector Node System (North-Star Goal)

### 5.1 Design Philosophy
- **Data-driven node graph, NOT Illustrator Appearance layers:**
  - A single vector geometry source (`Arc<PathData>`) can wire into multiple downstream modifier chains, Boolean ops, arrays, or outputs simultaneously.
  - Editing an upstream shape, corner radius, or numeric parameter live-updates every downstream branch with zero manual duplication.
- Integrates directly into Duckx Canvas's existing node graph engine (`crates/duckx-core/src/data/{nodes,graph}.rs` and `crates/gpui-duckx-desktop/src/nodes.rs`).

### 5.2 Core Socket & Value Extension (`crates/duckx-core`)
- Add `SocketType::Path` (or `Vector`) to `SocketType` and `SocketTypeUi` (distinct socket color token, compatible with `Path` inputs).
- Wire payload value: `Arc<PathData>` (pure, immutable, style-free, $O(1)$ clone, hashable/generation-keyed for evaluation & render caching).
- Optional styled vector bundle (`VectorGraphic { items: Vec<StyledPath> }`) only at the final `Style` / `Vector Output` stage so geometry nodes stay 100% style-agnostic.

### 5.3 Initial Vector Node Catalog

| Category | Node Kind | Inputs | Outputs | Underlying Pure Function |
|---|---|---|---|---|
| **Source** | `Vector Primitive` | `kind` (Rect/Ellipse/Polygon/Star), `width`, `height`, `sides`, `radius` | `Path` | `duckx_geom` / `VectorPath` builders |
| **Source** | `Canvas Path Input` | `object_id` reference | `Path` | Reads referenced `Payload::Path` geometry |
| **Modifier** | `Transform Path` | `Path`, `offset_xy`, `rotation`, `scale_xy` | `Path` | `PathData::transformed(Affine)` |
| **Modifier** | `Round Corners` | `Path`, `radius` | `Path` | `PathData::with_rounded_corners(...)` |
| **Modifier** | `Boolean / Pathfinder` | `Path A`, `Path B`, `op` (Unite/Subtract/Intersect/Exclude) | `Path` | `duckx_pathops::boolean(...)` |
| **Modifier** | `Compound Path` | `Path A`, `Path B`, `fill_rule` | `Path` | `PathData::make_compound(...)` |
| **Modifier** | `Outline Stroke` | `Path`, `width`, `cap`, `join` | `Path` | `kurbo::stroke` → `PathData` |
| **Modifier** | `Array / Repeat` | `Path`, `count`, `step_xy`, `step_angle` | `Path` | Loop `PathData::transformed` + compound |
| **Output** | `Vector Output` | `Path`, `fill`, `stroke`, `stroke_width` | Live canvas preview + **Bake to Path** / **Export SVG** | `PathGeometryCache` + `vector_paths_to_svg` |

### 5.4 Evaluation & Caching
- Reuse Duckx's existing upstream content-digest evaluation signature (`upstream_eval_signature`) so unmodified node branches skip recomputation.
- Cache evaluated `Arc<PathData>` per node output and pass directly into `PathGeometryCache` / `CanvasOutline` for live viewport preview.
- Provide a one-click **"Bake to Editable Path"** action on `Vector Output` that creates a standard `Payload::Path` on the canvas (1 undo step) while keeping the non-destructive node graph intact.

---

## Cross-Cutting Performance & Engineering Checklist

1. **GPUI `u16` Vertex Limit (65,535 vertices):** Before heavy traced artwork or large Stage 5 `Array` nodes, add contour-batching or `TessellationCache` mesh reuse in `duckx-render` / `gpui-duckx-desktop` so large paths silently dropping fills cannot happen.
2. **Strict Workspace Contracts (`AGENTS.md`):**
   - `#![forbid(unsafe_code)]` on all new geometry/pathops crates.
   - All document edits routed through `Session::exec(...)` operators (never direct `Document` mutation from UI).
   - Tabler icons only (verified in `assets/icons/tabler/outline/`, never committed).
   - Any `gpui-duckx*` API addition (e.g., new `SocketTypeUi::Path` or Smart Guide overlay helper) updated in `.agents/skills/gpui-duckx/` in the same change.
   - Commit `Cargo.lock` and update `THIRD_PARTY_NOTICES.md` whenever adding dependencies.
