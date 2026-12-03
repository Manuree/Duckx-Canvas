# Plan: Duckx Canvas SVG Vector System — Remaining Stages (Stage 2–5)

> [!NOTE]
> **Status:** Stage 1 (Vector Core, Compound Paths / Holes, SVG-to-Paths, Handle & Curve-Aware Round Corner fixes) is **complete and verified**. This document covers the remaining stages (**Stage 2 → Stage 5**), incorporating architectural patterns studied from [`storytold/vectorcraft`](https://github.com/storytold/vectorcraft) and aligned with Duckx Canvas's north-star goal.

> [!IMPORTANT]
> **North-Star Architecture Principle:** Duckx Canvas's vector system is designed for **non-destructive node-based vector dataflow** (Geometry Nodes style, where pure `Arc<PathData>` geometry flows through wires and can be reused across multiple branches) — **not** an Illustrator-style Appearance layer stack. Every operation added in Stages 2–4 MUST keep its geometry logic pure (`PathData -> PathData`, style-free, headless) so Stage 5 Vector Nodes reuse it directly with zero rewrite.

---

## 0. Completed Foundation (Stage 1 Recap)

Everything below is already implemented and tested in the workspace and serves as the direct foundation for Stages 2–5:

- **L0 Geometry Kernel (`crates/duckx-geom`):** Pure `f64` geometry on `kurbo` (`#![forbid(unsafe_code)]`, zero `Document`/UI deps) — `PathData`, `SubPath`, `PathAnchor`, `FillRule::{EvenOdd, NonZero}`, `StrokeCap`, `StrokeJoin`, `control_bounds()`, exact `tight_bounds()` (`ParamCurveExtrema`), hole-aware `fill_contains` / `stroke_contains` / `nearest_on_path`, curve-aware `round_corners`, safe `flatten`, and pure snap primitives (`snap.rs`).
- **Core Model & Ops (`crates/duckx-core`):** Multi-contour `VectorPath` backed by `PathData`, hole-aware `Document::hit_test`, `Document::object_tight_aabb`, read-only `snap_source::extract_object_snap_geometry`, `.duckx` v2 multi-subpath serialization, `SetPathFromBase`, `MakeCompoundPath`, `ReleaseCompoundPath`, `SetPathFillRule`, and `ConvertSvgToPaths` (disjoint-slot `replace_objects_with_paths` undo pattern).
- **Render & SVG (`crates/duckx-render` & `crates/gpui-duckx-desktop`):** Multi-contour `PathGeometryCache`, Lyon tessellation & `tiny_skia` rasterization honoring `FillRule`/caps/joins, `svg_to_vector` / `vector_paths_to_svg`, and multi-contour `CanvasOutline`.
- **Desktop Editor (`crates/duckx-app-desktop`):** Active-contour editing (`Tab` / click contour switch), vector path guide + handle arm stems + hollow handle knobs, drift-free curve-aware Round Corner, Make/Release Compound, Fill Rule toggle, and Convert SVG to Paths.

---

## Dependency Overview

```mermaid
flowchart LR
    S1["Stage 1: Vector Core & Holes (Done)"] --> S2["Stage 2: Pathfinder / Boolean (duckx-pathops)"]
    S1 --> S3["Stage 3: Snapping & Smart Guides"]
    S1 --> S4["Stage 4: Multi-Object Groups"]
    S2 --> S5["Stage 5: Non-Destructive Vector Nodes"]
    S4 --> S2B["Pathfinder Group Expansion"]
    S3 --> S5
```

---

## Stage 2 — Pathfinder & Boolean Operations (`crates/duckx-pathops`)

### 2.1 Goal
Provide robust, editable Boolean and Pathfinder operations on selected `Payload::Path` objects (including compound paths with holes), while keeping the geometry engine pure (`PathData -> PathData`) so Stage 5 Vector Nodes can call it directly.

### 2.2 Architecture (`crates/duckx-pathops`, L2 Pure Rust)
Create a dedicated workspace crate `crates/duckx-pathops` (`#![forbid(unsafe_code)]`, depends on `duckx-geom` and `kurbo`, **zero** dependency on `duckx-core` or GPUI):

- **Trait abstraction (`BooleanEngine`):**
  - Keeps algorithm choice decoupled from `duckx-core` and future Vector Nodes.
  - Exposes pure functions:
    - `boolean(op: BooleanOp, inputs: &[PathData], tol: f64) -> Result<PathData, PathOpError>`
    - `pathfinder(op: PathfinderOp, inputs: &[PathData], tol: f64) -> Result<Vec<PathData>, PathOpError>`
- **Primary Engine — Curve-Preserving (`linesweeper`, adapted from `vectorcraft`):**
  - Operates directly on cubic Bézier segments so circles, ellipses, and curved artwork stay smooth with minimal anchor count instead of turning into dense polylines.
  - Uses N-ary sweep with sparse per-input winding numbers (`Multi(Vec<(usize, i32)>)`) over `Topology` / `Arrangement` so multi-object operations (`Union`, `Divide`, etc.) execute in a single sweep.
  - **Safety & Stability Guards (lessons from `vectorcraft`):**
    1. Scale-aware epsilon `eps_for(bounds)`.
    2. Horizontal/near-degenerate segment pre-conditioning (`snap_horizontals`).
    3. Complexity budget guard (`sweep_fits_within`) to avoid pathological $O(N^2)$ freezes on huge traced inputs.
    4. `std::panic::catch_unwind` isolation around the sweep so numerical edge cases never crash the editor.
    5. Post-sweep `Tidy` pass: preserve original input anchors where untouched, merge split collinear/smooth segments cleanly, and drop zero-area slivers.
- **Fallback Engine — Polygon-Snapping (`i_overlay` + `kurbo::fit_to_bezpath_opt`):**
  - Automatically invoked if the primary engine returns an error, exceeds the complexity budget, or panics inside `catch_unwind`.
  - Flattens input cubics via `duckx_geom::flatten` (scale-relative tolerance), runs `i_overlay` (integer-snapping robustness on coincident/near-tangent edges, honoring each input's `FillRule`), then runs corner detection + `kurbo::fit_to_bezpath_opt` so straight segments stay straight and curves refit cleanly.

### 2.3 Operation Set

| Phase | Operation | Geometry Output | Result Style Rule |
|---|---|---|---|
| **2a (Core)** | **Unite (Union)** | 1 compound `PathData` covering union of all inputs | Front-most input style |
| **2a (Core)** | **Subtract (Minus Front)** | Back-most input minus all objects in front of it | Back-most input style |
| **2a (Core)** | **Intersect** | Area covered by every input | Front-most input style |
| **2a (Core)** | **Exclude (Xor)** | Regions covered an odd number of times | Front-most input style |
| **2a (Core)** | **Divide** | `Vec<PathData>` — one object per distinct non-overlapping region | Each fragment keeps style of the top-most input covering it |
| **2b (Extras)** | **Trim / Merge / Crop** | Composed from the same region arrangement | Per-fragment top-most style |
| **2b (Extras)** | **Outline Stroke** | Converts stroked path to filled `PathData` via `kurbo::stroke` | Stroke color becomes fill color |

### 2.4 Core Integration (`crates/duckx-core`)
- Add `duckx-pathops` dependency to `crates/duckx-core/Cargo.toml`.
- Add `CommittedEdit::Pathfinder` in `crates/duckx-core/src/ops/history.rs`.
- Add `PathfinderApply { op: PathfinderOp, ids: Vec<ObjectId> }` in `crates/duckx-core/src/ops/path.rs`:
  - Orders `ids` by `Document::stack_order()` (z-order determines front/back).
  - Maps each input `VectorPath` to world space via `transform.to_affine(path.size())` after `resolved_geometry(transform.scale)` (baking `corner_radius`, rotation, and scale).
  - Calls `duckx_pathops::pathfinder(...)`. Never mutates document if the engine errors or returns empty (for valid empty Subtract/Intersect results, reject cleanly or remove with feedback without leaving invalid paths).
  - Normalizes each result `PathData` via `shift_to_origin()` into a fresh `VectorPath` (`Transform2D` = pure translation).
  - Commits in **one undo step** using the disjoint-slot `replace_objects_with_paths` helper (add new objects first, remove originals, select results). Undo restores original `ObjectId`s and z-order identically.
  - Non-path inputs (`Svg`, `Text`, etc.) fail `poll()` cleanly with a user-actionable hint (e.g., convert SVG to paths first).

### 2.5 Desktop UI (`crates/duckx-app-desktop`)
- Add compact Tabler icon-only Pathfinder section to the multi-select `ObjectBar` (when 2+ `Payload::Path` objects are selected) and right-click context menu, following `AGENTS.md` Rules 3 & 8:
  - Verify all icon names exist in `assets/icons/tabler/outline/` (e.g., `layers-union`, `layers-subtract`, `layers-intersect`, `layers-difference`, plus Divide icon).
  - Tuck secondary ops (Phase 2b: Trim/Merge/Crop/Outline Stroke) into a compact `ObjectBarItem::popover_for(...)` rather than expanding the bar.

### 2.6 Verification & Compliance
- Commit `Cargo.lock` (`cargo check --workspace --locked`) and register new crates (`linesweeper`, `i_overlay`, transitive deps) in `THIRD_PARTY_NOTICES.md`.
- **Unit & Property Tests:**
  - Area identity checks: $\text{Area}(A \cup B) \approx \text{Area}(A) + \text{Area}(B) - \text{Area}(A \cap B)$.
  - Subtract creating a hole (2 contours), Divide fragment count + style assignment, non-overlapping & identical inputs, coincident edges, near-tangent circles, rotated/scaled world-space accuracy, and single-step undo/redo.

---

## Stage 3 — Snapping & Smart Guides

### 3.1 Goal
Provide fast, crisp alignment snapping and visual Smart Guides across Object transforms, `BoxDraft` creation, Pen drawing, and Path Edit mode — without per-frame document scans or lag on large canvases.

### 3.2 Architecture (Adapted from `storytold/vectorcraft` `crates/tools/src/guides/*`)
Built directly on Stage 1's `duckx_geom::snap` and `duckx_core::snap_source`:

- **Snapshot-at-Gesture-Start (`SnapTargets`):**
  - Built **once** when a drag/gesture begins (`Move`, `Scale`, `BoxDraft`, `Pen`, `EditPath` drag), excluding the currently moving object ID(s).
  - Populated from `Document::query_viewport(...)` (visible + nearby margin) using `extract_object_snap_geometry(document, id)` and `Document::object_tight_aabb(id)` (exact curve extrema from `duckx-geom`, NOT bloated control hulls).
  - **Hard complexity budget:** Cap at ~20,000 snap targets (prioritizing visible objects closest to cursor) so huge documents stay responsive.
  - **Sorted indices for $O(\log N)$ queries:**
    - `x_lines: Vec<SnapLine>` sorted by `x` (left, center, right of each object's tight AABB)
    - `y_lines: Vec<SnapLine>` sorted by `y` (top, middle, bottom of each object's tight AABB)
    - `anchors: Vec<SnapAnchor>` (path anchor points & endpoints for Pen / EditPath point snapping)
    - `segments: Vec<SnapSegment>` (optional on-path / intersection targets in EditPath / Pen)
    - Queried via `partition_point` within screen-space threshold (`~6px / viewport.zoom()`).
- **Pure Query Output:**
  - `SnapQuery::resolve(candidate_bounds_or_point, targets, config) -> SnapResult { snapped_delta: Vec2, guides: Vec<SnapGuideOverlay> }`
  - `SnapGuideOverlay`:
    - `AlignmentLine { axis, coord, span_min, span_max }` (accent 1px guide spanning between the snapped objects)
    - `TargetPoint { at: Vec2, kind: SnapKind }` (small tick/cross marker on anchor or intersection snap)
    - `SpacingBadge { ... }` (optional equal-gap indicator between 3+ objects in Phase 3b)

### 3.3 Integration Points
- Add domain sub-struct `SnapState` in `crates/duckx-app-desktop/src/editor/snap.rs` (owning `.reset()` wired into `clear_document_transient_state()` per `AGENTS.md` Rule 9).
- **Modifier override:** Holding `Alt` (when not duplicating) or a dedicated snap toggle cleanly bypasses snapping mid-drag; `Shift` composes with angle/axis constraint.
- Wire into:
  1. **Object Translate & Scale** (snap moving selection's left/center/right & top/middle/bottom edges against `SnapTargets`, plus grid snap when enabled).
  2. **BoxDraft Creation** (snap start & current corners to grid, object edges, and anchors).
  3. **Pen Tool & Path Edit Mode** (snap anchors to other anchors, horizontal/vertical alignment with sibling anchors on the same path, grid, and 45° angle constraints).
- Render `guides` as a lightweight `canvas(...)` layer inside `workspace.stage_overlay(...)` using theme tokens (never hardcoded theme overrides).

### 3.4 Verification
- Pure unit tests for `SnapTargets` binary search, priority tie-breaking (anchor > edge > grid), tight-bounds alignment on curved Bézier paths (handles sticking out must NOT create phantom guide lines), and budget clamping.

---

## Stage 4 — Multi-Object Persistent Groups (`Payload::Group`)

### 4.1 Goal
Introduce persistent grouping that works uniformly across **all** canvas object types (`Path`, `Text`, `Image`, `Svg`, `Line`, `Draw`, nested `Group`), not just vectors, while keeping transform math simple and reliable.

### 4.2 Architecture (`crates/duckx-core`)
- **Reuse existing `Object.parent` membership model** (proven by `Frame`):
  - Add `Payload::Group(Group)` — invisible container (no fill/stroke/label chrome) whose bounds are the tight union of its members.
  - Children retain world-space `Transform2D` (no hierarchical matrix stack to complicate hit-testing, spatial index, or undo).
  - Moving, scaling, rotating, duplicating, or deleting a `Group` expands members recursively via the shared parent-membership helper.
  - Implement the full `AGENTS.md` Rule 7 contract (`ResizeMode`, `set_frame_size`, `scale_parameters`) and `.duckx` v2 `FilePayload::Group`.
- **Operators (1 undo step each):**
  - `GroupObjects { ids }` (`Ctrl+G`) — creates `Payload::Group`, reparents selected objects (respecting z-order), selects group.
  - `UngroupObjects { id }` (`Ctrl+Shift+G`) — reparents children to group's parent, removes empty group, selects children.
- **Vector & Pathfinder Integration:**
  - `ConvertSvgToPaths` optionally wraps multi-path SVG imports into a `Group` so imported artwork moves as one unit.
  - `PathfinderApply` and `MakeCompoundPath` recursively expand selected `Group`s into leaf `Payload::Path` objects.

### 4.3 Desktop UX
- Single-click hits and selects the top-level `Group`.
- Double-click enters group edit / isolation scope to select or edit individual child objects (`Escape` or click outside exits).
- Context menu & shortcuts (`Ctrl+G`, `Ctrl+Shift+G`).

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
