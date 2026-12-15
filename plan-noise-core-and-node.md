# Plan: Clean-Room Noise Core (`crates/duckx-noise`) & Noise Node

> [!IMPORTANT]
> **Clean-Room & Workspace Mandates (ข้อบังคับสำคัญ):**
> - **Clean-Room Implementation:** เขียนใหม่ทั้งหมดจากศูนย์ใน Pure Rust (`unsafe_code = "deny"` ตาม workspace lints) + WGSL Compute Shaders — **ห้ามคัดลอกหรือ port โค้ด** จาก `storytold/texturecraft` หรือ noise crate ภายนอก ให้นำมาเฉพาะแนวคิดและสเปกเชิงฟังก์ชัน (deterministic 2D/3D noise, fractals, Worley/Voronoi cellular, domain warping, seamless tiling, และ procedural patterns)
> - **Reference Architecture (`crates/duckx-dof`):** ยึดโครงสร้างและคุณภาพตาม `crates/duckx-dof` (standalone crate ไร้ UI dependency, แบ่ง `NoiseBackend` trait, เริ่มจาก CPU `rayon` + `&AtomicBool` cancel แล้วต่อยอด GPU `wgpu` compute + Naga offline validation + automatic CPU fallback)
> - **Workspace Rules (`AGENTS.md`):**
>   - **Tabler Icons Only:** ใช้ไอคอนจาก `assets/icons/tabler/outline/` (ดึงผ่าน `scripts/fetch-icons.ps1`) เท่านั้น ห้ามเพิ่ม SVG เองและห้าม commit ไฟล์ไอคอน
>   - **Strict Core/UI Boundary:** UI ห้ามแก้ `Document` โดยตรง (`Session::document_mut()` เป็น `#[cfg(test)] pub(crate)`) ทุกการแก้ไขต้องผ่าน `Session::exec(...)` หรือ `ActiveModalOp::PayloadEdit` (`invoke_payload_edit` / `modal_update_payload` / `modal_confirm` / `modal_cancel`)
>   - **Headless / CLI / MCP Lockstep (`AGENTS.md` §2.11):** เมื่อเพิ่ม `NodeKind::Noise` ใน `duckx-core` และ `duckx-render` ต้องอัปเดต `duckx-core/src/{schema.rs,command.rs,lint.rs}`, `duckx-cli/src/{lib.rs,schema_cmd.rs,mcp.rs}`, และ `.agents/skills/duckx-headless/SKILL.md` ให้ทำงานร่วมกันได้ครบทั้ง default และ `--no-default-features`

---

## Dependency Overview

```mermaid
flowchart LR
    P1["Phase 1: duckx-noise 2D & 3D Primitives"] --> P2["Phase 2: Fractals, Warp, Patterns & CpuBackend"]
    P2 --> P3["Phase 3: duckx-core Data Model, Sockets & v2 IO"]
    P3 --> P4["Phase 4: duckx-render Eval & duckx-cli / MCP Parity"]
    P4 --> P5["Phase 5: duckx-app-desktop Noise Node UI"]
    P2 --> P6["Phase 6: wgpu WGSL GpuBackend & CPU Fallback"]
    P6 --> P4B["AutoBackend Hookup in duckx-render"]
```

---

## 1. Architecture & Public API Contract (`crates/duckx-noise`)

### 1.1 Proposed Crate Layout

- `Cargo.toml` (workspace root): เพิ่ม `"crates/duckx-noise"` ใน `workspace.members` และ `duckx-noise = { path = "crates/duckx-noise" }` ใน `workspace.dependencies`
- `crates/duckx-noise/Cargo.toml`:
  - `edition.workspace = true`, `rust-version.workspace = true`, `license.workspace = true`, `publish.workspace = true`, `[lints] workspace = true` (`unsafe_code = "deny"`)
  - Dependencies: `rayon.workspace = true`
  - Phase 6 GPU feature (โครงสร้างเดียวกับ `crates/duckx-dof/Cargo.toml`):
    - `[features]`: `default = ["gpu"]`, `gpu = ["dep:wgpu", "dep:bytemuck", "dep:pollster", "dep:log"]`
    - Optional deps: `bytemuck`, `log`, `pollster`, `wgpu` (`.workspace = true`, features `["std", "wgsl", "vulkan", "dx12", "metal"]`)
    - `[dev-dependencies]`: `naga = { workspace = true, features = ["wgsl-in", "spv-out", "hlsl-out", "msl-out"] }`
- Source files inside `crates/duckx-noise/`:
  - `src/lib.rs` — public types, `NoiseSettings`, `NoiseSample`, `NoiseRenderRequest`, `ExternalWarp`, `NoiseBackend`, `CpuBackend`, `AutoBackend`, `NoiseError`, `eval_2d`, `eval_3d`, `eval_sample_2d`, `eval_sample_3d`, input sanitization
  - `src/hash.rs` — stateless deterministic 2D/3D `u32` integer hash และ unit gradient tables (bitwise arithmetic ที่ port เป็น WGSL ได้ผลตรงกันทุกแพลตฟอร์ม)
  - `src/math.rs` — `fade_quintic`, `fade_cubic`, `lerp`, `smin_poly`, `wrap_period_i32`, `sanitize_f32`
  - `src/value.rs` — 2D & 3D Value noise (periodic & non-periodic)
  - `src/perlin.rs` — 2D & 3D Gradient / Perlin noise (periodic & non-periodic)
  - `src/simplex.rs` — 2D & 3D OpenSimplex-style lattice noise + seamless tileable mapping
  - `src/worley.rs` — 2D & 3D Worley / Voronoi cellular noise (`Euclidean`, `Manhattan`, `Chebyshev`; `F1`, `F2`, `F2MinusF1`, `SmoothF1`, `CellId`; `jitter`; periodic & non-periodic; returns `WorleySample { value: f32, cell_id: u32, cell_rgb: [u8; 3] }`)
  - `src/fractal.rs` — `Single`, `Fbm`, `Ridged`, `Billow`, `Turbulence`, `octaves` (`1..=12`), `lacunarity`, `persistence`, integer-aligned period scaling เมื่อ `tileable == true`, amplitude normalization ให้อยู่ในช่วง `[0.0, 1.0]`
  - `src/warp.rs` — 2D/3D self-domain warp (1–2 pass fBM offset) + external RGBA8 warp field bilinear sampling
  - `src/patterns.rs` — clean-room 2D & 3D procedural patterns: `Clouds`, `Marble`, `Wood`, `Grunge`
  - `src/render.rs` — `CpuBackend` แบ่งงาน `rayon` ทีละ 64 แถว พร้อมเช็ก `&AtomicBool` cancel, รองรับ `NoiseColorMode`, `contrast`, `brightness`, `invert`
  - `src/gpu.rs` & `src/shaders/*.wgsl` — Phase 6 `wgpu` compute backend (`common.wgsl`, `basis.wgsl`, `patterns.wgsl`, `noise_main.wgsl`)
  - `examples/noise_bench.rs` — benchmark เวลาประมวลผล 512×512 และ 2048×2048 ในทุก basis และ pattern

### 1.2 Explicit Public Rust API Types

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoiseDimension {
    D2,
    D3 { z: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoiseKind {
    Value,
    #[default]
    Perlin,
    Simplex,
    Worley,
    Clouds,
    Marble,
    Wood,
    Grunge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FractalMode {
    Single,
    #[default]
    Fbm,
    Ridged,
    Billow,
    Turbulence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum DistanceMetric {
    #[default]
    Euclidean,
    Manhattan,
    Chebyshev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum WorleyFeature {
    #[default]
    F1,
    F2,
    F2MinusF1,
    SmoothF1,
    CellId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoiseColorMode {
    #[default]
    Grayscale,
    ColorRamp {
        color_a: [u8; 4],
        color_b: [u8; 4],
    },
    CellColor,
}

#[derive(Clone, Copy, Debug)]
pub struct ExternalWarp<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub strength: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseSample {
    pub value: f32,
    pub cell_id: u32,
    pub cell_rgb: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseSettings {
    pub dimension: NoiseDimension,
    pub kind: NoiseKind,
    pub fractal: FractalMode,
    pub seed: u32,
    pub scale: f32,
    pub offset: [f32; 2],
    pub tileable: bool,
    pub octaves: u8,
    pub lacunarity: f32,
    pub persistence: f32,
    pub metric: DistanceMetric,
    pub worley_feature: WorleyFeature,
    pub jitter: f32,
    pub warp_strength: f32,
    pub warp_scale: f32,
    pub contrast: f32,
    pub brightness: f32,
    pub invert: bool,
    pub color_mode: NoiseColorMode,
}

pub struct NoiseRenderRequest<'a> {
    pub width: u32,
    pub height: u32,
    pub settings: NoiseSettings,
    pub warp: Option<ExternalWarp<'a>>,
}

pub trait NoiseBackend {
    fn render_rgba8(
        &self,
        req: &NoiseRenderRequest<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, NoiseError>;
}

// Direct point-evaluation API (ใช้ได้อิสระนอกบริบทภาพ 2D)
pub fn eval_2d(x: f32, y: f32, settings: &NoiseSettings) -> f32;
pub fn eval_3d(x: f32, y: f32, z: f32, settings: &NoiseSettings) -> f32;
pub fn eval_sample_2d(x: f32, y: f32, settings: &NoiseSettings) -> NoiseSample;
pub fn eval_sample_3d(x: f32, y: f32, z: f32, settings: &NoiseSettings) -> NoiseSample;
```

### 1.3 Key Mathematical Invariants

1. **Stateless Integer Hash (`u32`):** ห้ามใช้ mutable RNG state หรือ global permutation table ที่สร้างปัญหา thread-safety / GPU divergence ให้ใช้ integer bit-mixing hash บน `(ix, iy, seed)` และ `(ix, iy, iz, seed)` เสมอ
2. **Exact Periodicity (Seamless Tiling):** เมื่อ `tileable == true`:
   - กำหนด `period = scale.round().clamp(1.0, 256.0) as u32` เป็น integer lattice period ต่อ 1 tile (`[0.0, 1.0)`)
   - สำหรับ multi-octave fractals ให้ snap `lacunarity` ของช่วง periodic เป็นจำนวนเต็ม `>= 2` (หรือคำนวณ `period_i = period_0 * lacunarity_int.pow(i)`) เพื่อรับประกันว่า **ทุก octave** บรรจบที่ขอบ X, Y (และ Z สำหรับ 3D) แบบ 100% ไม่มีรอยต่อ
3. **Tileable Simplex Invariant:** โหมด `Simplex` เมื่อ `tileable == true` ต้องไร้รอยต่อจริงทั้ง 2D และ 3D (เช่น 4D torus embedding `(cos 2πu, sin 2πu, cos 2πv, sin 2πv)` สำหรับ 2D tileable Simplex หรือ periodic lattice projection ที่พิสูจน์ขอบต่อเนื่องได้ด้วย test)
4. **Sanitization & Finite Bounds:** ค่าอินพุต `NaN` / `Inf` หรือสุดโต่ง (`scale <= 0`, `octaves == 0`, `jitter < 0`) ต้องถูก sanitize ด้วย `NoiseSettings::sanitized()` ก่อนคำนวณ และผลลัพธ์ `value` ต้อง finite และ clamp อยู่ใน `[0.0, 1.0]` ก่อนแปลงเป็น `u8`

---

## 2. Phase 1 — Clean-Room Math Foundation (`crates/duckx-noise`: 2D & 3D Primitives)

### Goal
สร้าง crate `crates/duckx-noise` และฐานคณิตศาสตร์ Noise 2D & 3D ที่ deterministic, ไร้ `unsafe`, และรองรับทั้งแบบปกติและแบบไร้รอยต่อ (Tileable)

### Target Files
- Modify: `Cargo.toml` (เพิ่มสมาชิก workspace + `duckx-noise` path dep)
- Create:
  - `crates/duckx-noise/Cargo.toml`
  - `crates/duckx-noise/src/lib.rs`
  - `crates/duckx-noise/src/hash.rs`
  - `crates/duckx-noise/src/math.rs`
  - `crates/duckx-noise/src/value.rs`
  - `crates/duckx-noise/src/perlin.rs`
  - `crates/duckx-noise/src/simplex.rs`
  - `crates/duckx-noise/src/worley.rs`

### Requirements
- **Hash & Math (`hash.rs`, `math.rs`):** `hash2(i32, i32, u32) -> u32`, `hash3(i32, i32, i32, u32) -> u32`, `hash_to_unit_f32(u32) -> f32` ใน `[0.0, 1.0)`, `wrap_period_i32(i32, u32) -> i32` (ต้อง handle ค่าติดลบถูกต้องด้วย `rem_euclid`), `fade_quintic(t)` (`6t^5 - 15t^4 + 10t^3`), `smin_poly(a, b, k)`.
- **Value Noise (`value.rs`):** bilinear interpolation (2D) และ trilinear interpolation (3D) ด้วย `fade_quintic`, รองรับ `period: Option<u32>`.
- **Perlin / Gradient Noise (`perlin.rs`):** 2D unit-circle gradients & 3D lattice gradients (เช่น 12/16 balanced directions) + dot product + quintic interpolation, normalize ผลให้อยู่ในช่วง `[0.0, 1.0]`, รองรับ `period: Option<u32>`.
- **Simplex Noise (`simplex.rs`):** 2D & 3D simplex/skewed-grid gradient noise + tileable periodic mode, normalize ให้อยู่ในช่วง `[0.0, 1.0]`.
- **Worley / Voronoi (`worley.rs`):** ค้นหา cell ข้างเคียง `3×3` (2D) และ `3×3×3` (3D), รองรับ `DistanceMetric::{Euclidean, Manhattan, Chebyshev}`, `WorleyFeature::{F1, F2, F2MinusF1, SmoothF1, CellId}`, `jitter` (`0.0..=1.0`), `period: Option<u32>`, คืน `WorleySample { value, cell_id, cell_rgb }`.

### Unit Tests Required
- **Determinism:** seed เดียวกันได้ค่า bit-exact เหมือนกัน; seed ต่างกันได้ค่าต่างกัน
- **Range & Finite:** สุ่ม grid กว้างทั้งพิกัดบวกและลบ — ทุกค่าต้องไม่เป็น `NaN`/`Inf` และอยู่ใน `[0.0, 1.0]`
- **Seamless Edge Continuity (`tileable = true`):**
  - 2D: `|f(0.0, y) - f(1.0, y)| < 1e-5` และ `|f(x, 0.0) - f(x, 1.0)| < 1e-5` สำหรับ `Value`, `Perlin`, `Simplex`, `Worley`
  - 3D: ทดสอบเพิ่มแกน Z (`|f(x, y, 0.0) - f(x, y, 1.0)| < 1e-5`)
- **Worley Invariants:** `F2 >= F1`, `F2MinusF1 >= 0.0`, `CellId` คงที่เมื่อขยับเล็กน้อยภายในจุดศูนย์กลาง cell
- **Sanitization:** ส่ง `NaN`, `Inf`, `-Inf`, `scale = 0.0`, `jitter = -5.0` แล้วไม่ panic และคืนค่า `[0.0, 1.0]`

### Exit Criteria & Verification Commands
```powershell
cargo test -p duckx-noise
cargo clippy -p duckx-noise --no-deps --all-targets -- -D warnings
```

---

## 3. Phase 2 — Fractals, Domain Warping, Procedural Patterns & `CpuBackend` (`crates/duckx-noise`)

### Goal
ต่อยอด primitives ให้รองรับ multi-octave fractals, domain warping (ทั้ง self-warp และ external image warp), procedural patterns 4 แบบหลัก, และการ render เป็น RGBA8 ผ่าน `CpuBackend` แบบ multi-threaded (`rayon`) ที่ยกเลิกได้ระหว่างแถบ

### Target Files
- Create:
  - `crates/duckx-noise/src/fractal.rs`
  - `crates/duckx-noise/src/warp.rs`
  - `crates/duckx-noise/src/patterns.rs`
  - `crates/duckx-noise/src/render.rs`
  - `crates/duckx-noise/examples/noise_bench.rs`
- Modify: `crates/duckx-noise/src/lib.rs`

### Requirements
- **Fractal Layering (`fractal.rs`):**
  - โหมด `Single`, `Fbm`, `Ridged` (`1.0 - |n*2 - 1|` weighted), `Billow` (`|n*2 - 1|`), `Turbulence`
  - `octaves` (`1..=12`), `lacunarity`, `persistence` + amplitude normalization กลับเป็น `[0.0, 1.0]`
  - เมื่อ `tileable == true`: คูณ `period` ด้วย integer lacunarity ต่อ octave เพื่อให้ multi-octave fractal ไร้รอยต่อ 100%
- **Domain Warping (`warp.rs`):**
  - **Self-Warp:** เมื่อ `warp_strength > 0.0` (และไม่มี external warp หรือทำงานร่วมกัน) ใช้ 2D/3D fBM ที่ `seed + offset` ต่างกันมาบิด `(u, v)` / `(u, v, w)` โดยหาก `tileable == true` ตัว warp field ต้องใช้ periodic mode ด้วยเพื่อไม่ให้เกิดตะเข็บที่ขอบ
  - **External Warp (`ExternalWarp`):** รับภาพ RGBA8 ภายนอก (bilinear sample ที่ UV `(u, v)`), แปลงช่อง R, G เป็นเวกเตอร์ `((r - 0.5) * 2.0, (g - 0.5) * 2.0) * warp_strength * alpha` (wrap UV เมื่อ `tileable == true`, clamp `[0, 1]` เมื่อ `false`)
- **Procedural Patterns (`patterns.rs` — Clean-Room, รองรับทั้ง 2D & 3D):**
  - `Clouds`: multi-octave fBM / billow ผสมความหนาแน่นที่ปรับด้วย contrast/balance
  - `Marble`: sinusoidal veins (`sin((u + v) * freq + warp_fbm * amp)`) ใช้ได้ทั้ง 2D และ 3D
  - `Wood`: concentric / radial rings + axial modulation + fine grain warp
  - `Grunge`: macro blotch fBM + cellular/Worley breakup + micro speckle detail
- **`CpuBackend` (`render.rs`):**
  - Render straight-alpha `RGBA8` (`width * height * 4` bytes) ด้วย `rayon` แบ่ง strip ละ `64` แถว (`STRIP_ROWS = 64`)
  - ตรวจ `cancel.load(Ordering::Relaxed)` ก่อนและระหว่างแต่ละ strip — คืน `Ok(None)` ทันทีเมื่อถูกยกเลิก
  - Post-shaping pipeline: `brightness`, `contrast`, `invert` -> `NoiseColorMode` (`Grayscale`, `ColorRamp { color_a, color_b }`, `CellColor`)
  - ตรวจ overflow / invalid dimensions (`width == 0 || height == 0` หรือขนาด buffer เกิน `isize::MAX`) คืน `Err(NoiseError::...)`
- **Benchmark (`examples/noise_bench.rs`):** วัดเวลาสำหรับ `512×512` และ `2048×2048` ครอบคลุม `Perlin`, `Simplex`, `Worley`, `Clouds`, `Marble`, `Wood`, `Grunge`

### Exit Criteria & Verification Commands
```powershell
cargo test -p duckx-noise
cargo run -p duckx-noise --example noise_bench --release
cargo clippy -p duckx-noise --no-deps --all-targets -- -D warnings
```

---

## 4. Phase 3 — Core Data Model, Sockets & `.duckx` v2 Persistence (`duckx-core`)

### Goal
เพิ่ม `NodeKind::Noise` และ `NodeParams::Noise` เข้าในระบบ data model, socket schema, headless command, linter, และการเซฟ/โหลด `.duckx` v2 ของ `duckx-core` โดยคง boundary ที่ `duckx-core` ไม่พึ่ง `wgpu` หรือ UI

### Target Files
- Modify:
  - `crates/duckx-core/src/data/node_payload.rs`
  - `crates/duckx-core/src/data/nodes.rs`
  - `crates/duckx-core/src/data/graph.rs`
  - `crates/duckx-core/src/data/node_group.rs`
  - `crates/duckx-core/src/io_v2.rs`
  - `crates/duckx-core/src/io.rs`
  - `crates/duckx-core/src/share.rs`
  - `crates/duckx-core/src/schema.rs`
  - `crates/duckx-core/src/command.rs`
  - `crates/duckx-core/src/lint.rs`
  - `crates/duckx-core/src/lib.rs`

### Requirements
- **`NodeKind::Noise` & `NodeParams::Noise` (`node_payload.rs`):**
  - เพิ่ม `NodeKind::Noise` ใน `NodeKind::ALL`, `category() -> NodeCategory::ImageProcessing`, `as_str() -> "noise"`, `parse("noise")`, `label() -> "Noise"`, `icon()` (ใช้ชื่อ Tabler outline icon ที่มีอยู่จริงใน `assets/icons/tabler/outline/` เช่น `"grain"` หรือ `"wave-sine"` — ตรวจสอบก่อนใช้)
  - กำหนด Core enums/structs ที่เบาและ `Serialize`/`Deserialize` ได้ (เช่น `NoiseNodeDimension`, `NoiseNodeKind`, `NoiseFractalMode`, `NoiseDistanceMetric`, `NoiseWorleyFeature`, `NoiseColorMode`, `NoiseNodeParams` หรือ fields ใน `NodeParams::Noise`) พร้อม `default_for(NodeKind::Noise)` (เช่น `width: 512`, `height: 512`, `scale: 4.0`, `octaves: 4`, `lacunarity: 2.0`, `persistence: 0.5`, `jitter: 1.0`, `contrast: 1.0`, `brightness: 0.0`, `tileable: true` หรือ `false` ตามความเหมาะสม)
  - อัปเดต `node_height`, `hash_params` / generation tracking, และ sanitize helpers
- **Static Socket Schema (`nodes.rs`):**
  - Reuse `SocketKey` ที่มีอยู่แล้ว (`IMAGE`, `WIDTH`, `HEIGHT`, `SCALE`, `X`, `Y`) และเพิ่มเฉพาะ key ใหม่: `SEED`, `Z`, `OCTAVES`, `PERSISTENCE`, `LACUNARITY`, `WARP_STRENGTH`, `CONTRAST`, `BRIGHTNESS` ใน `from_name` และ `display_label`
  - กำหนด `NODE_NOISE`:
    - **Inputs:** `image` (`SocketType::Image`, optional — ใช้ยึดขนาดภาพและ/หรือเป็น External Domain Warp), `width` (`Number`), `height` (`Number`), `scale` (`Number`), `seed` (`Number`), `z` (`Number`), `octaves` (`Number`), `persistence` (`Number`), `lacunarity` (`Number`), `warp_strength` (`Number`), `contrast` (`Number`), `brightness` (`Number`)
    - **Output:** `image` (`SocketType::Image`)
- **Persistence & Schema (`io_v2.rs`, `io.rs`, `share.rs`, `schema.rs`, `command.rs`, `lint.rs`):**
  - `.duckx` v2 (`io_v2.rs`) ต้อง serialize/deserialize `Noise` node ด้วย `#[serde(deny_unknown_fields)]` อย่างเคร่งครัด และต้องไม่ทำให้ไฟล์ `.duckx` เดิมที่ไม่มี `Noise` node พัง
  - `schema.rs` & `command.rs`: รองรับการสร้าง, อ่าน, merge-patch, และ bind `$alias` บน `Noise` node ผ่าน JSON headless commands
  - `lint.rs`: ตรวจค่าผิดปกติ เช่น `width <= 0` หรือ `height <= 0` เมื่อไม่ได้ต่อ `image` input

### Common Pitfalls to Watch
- `io_v2.rs` ใช้ `#[serde(deny_unknown_fields)]` — ชื่อ field ระหว่าง `V2*` serialization struct กับ `schema.rs` ต้องตรงกันและไม่ขาด/เกิน
- ตรวจสอบทุก `match` บน `NodeKind` และ `NodeParams` ใน `graph.rs`, `node_group.rs`, `share.rs` ให้ครบแบบ exhaustive

### Exit Criteria & Verification Commands
```powershell
cargo test -p duckx-core
cargo clippy -p duckx-core --no-deps --all-targets -- -D warnings
```

---

## 5. Phase 4 — Render Pipeline & Headless CLI / MCP Parity (`duckx-render` + `duckx-cli`)

### Goal
เชื่อมต่อ `crates/duckx-noise` เข้ากับการประมวลผลกราฟของ `duckx-render` และทำให้ `duckx-cli` + MCP Server + `duckx-headless` skill รองรับ Noise Node ครบถ้วนตามกฎ lockstep (`AGENTS.md` §2.11)

### Target Files
- Modify:
  - `crates/duckx-render/Cargo.toml` (เพิ่ม `duckx-noise.workspace = true`)
  - `crates/duckx-render/src/lib.rs`
  - `crates/duckx-render/src/node_ops.rs`
  - `crates/duckx-render/src/node_eval.rs`
  - `crates/duckx-cli/src/lib.rs`
  - `crates/duckx-cli/src/schema_cmd.rs`
  - `crates/duckx-cli/src/mcp.rs`
  - `.agents/skills/duckx-headless/SKILL.md`
- Create: `crates/duckx-render/src/noise.rs` (adapter ลักษณะเดียวกับ `crates/duckx-render/src/depth_of_field.rs`)

### Requirements
- **Adapter (`crates/duckx-render/src/noise.rs`):**
  - แปลง `NodeParams::Noise` + scalar inputs (`width`, `height`, `scale`, `seed`, `z`, `octaves`, `persistence`, `lacunarity`, `warp_strength`, `contrast`, `brightness`) + optional wired `DecodedImage` เป็น `duckx_noise::NoiseRenderRequest`
  - เรียก `CpuBackend` (และเปลี่ยนเป็น `AutoBackend` ใน Phase 6) แล้วแปลงผล RGBA8 กลับเป็น `DecodedImage`
- **Resolution & Preview Invariant (`node_ops.rs`, `node_eval.rs`):**
  - **Resolution Rule:**
    - ถ้าต่อสาย `SocketKey::IMAGE` เข้ามา: ขนาด output ใช้ `(wired_img.width, wired_img.height)` และส่ง buffer ภาพนั้นเป็น `ExternalWarp` เมื่อ `warp_strength > 0.0` (และ/หรือเปิด flag ใช้ warp จาก input)
    - ถ้าไม่ได้ต่อสาย `SocketKey::IMAGE`: ใช้ `(width, height)` จาก node params / wired `width`, `height` sockets และย่อตาม `EvalResolution::Preview` เหมือนกลไกของ `Blank`
  - **Critical UV Invariant:** การย่อขนาดแบบ Preview ต้องลดเฉพาะจำนวนพิกเซล `(w, h)` ของ output เท่านั้น **ห้ามเปลี่ยนขอบเขต UV `[0.0, 1.0)`** เพื่อให้ภาพ Preview 50% มีลวดลายและสัดส่วนตรงกับภาพ Full-Res 1:1
  - **Caching & Cancellation:** คีย์แคชของ `node_eval.rs` ต้องรวม `params_hash`, `scalar_inputs`, upstream `image` fingerprint, และ target `(w, h)`; ยกเลิกงานทันทีเมื่อ `&AtomicBool` เป็น true
- **Headless CLI & MCP Parity (`duckx-cli`, `SKILL.md`):**
  - เพิ่ม `noise` เข้า `command_catalog()`, inspect, batch exec, node eval, export, และ MCP tools (`exec`, `inspect`, `export`, `render_node`)
  - ตรวจสอบ `#[cfg(feature = "render")]` feature-gating ให้ `--no-default-features` คอมไพล์และผ่านเทสต์ได้สะอาด
  - อัปเดต `.agents/skills/duckx-headless/SKILL.md` ให้มีเอกสาร/ตัวอย่างการใช้งาน Noise Node

### Exit Criteria & Verification Commands
```powershell
cargo test -p duckx-render
cargo test -p duckx-cli
cargo test -p duckx-cli --no-default-features
cargo clippy -p duckx-cli --no-deps --all-targets -- -D warnings
cargo clippy -p duckx-cli --no-default-features --no-deps --all-targets -- -D warnings
```

---

## 6. Phase 5 — Desktop Node Card UI & Live Preview (`duckx-app-desktop`)

### Goal
สร้าง UI ของ Noise Node บน Canvas ที่กะทัดรัด อ่านง่าย แสดงเฉพาะพารามิเตอร์ที่เกี่ยวข้องกับโหมดที่เลือก และรองรับ live preview + 1-step Undo/Redo ผ่าน `PayloadEdit`

### Target Files
- Modify:
  - `crates/duckx-app-desktop/src/editor/nodes_ui/mod.rs`
  - `crates/duckx-app-desktop/src/editor/nodes_ui/card_params_a.rs`
  - `crates/duckx-app-desktop/src/editor/nodes_ui/card_params_b.rs`
  - `crates/duckx-app-desktop/src/editor/nodes_ui/bar.rs`
  - `crates/duckx-app-desktop/src/editor/nodes_ui/popovers.rs`
  - `crates/duckx-app-desktop/src/editor/place_search.rs`
  - `crates/duckx-core/src/data/node_payload.rs` (ปรับ `node_height` ให้ตรงกับแถว UI จริง)

### Requirements
- **Contextual UI Layout:**
  - Selector หลัก: `Dimension` (`2D` / `3D`), `Kind` (`Value` / `Perlin` / `Simplex` / `Worley` / `Clouds` / `Marble` / `Wood` / `Grunge`), `Fractal` (`Single` / `fBM` / `Ridged` / `Billow` / `Turbulence`), `Color Mode` (`Grayscale` / `Color Ramp` / `Cell Color`)
  - Conditional rows (ซ่อนช่องที่ไม่ใช้เพื่อลดความรก):
    - แสดง `Width` / `Height` เมื่อไม่ได้ต่อสาย `Image` input (ถ้าต่ออยู่ให้แสดงสถานะอ้างอิงขนาดจาก input)
    - แสดง `Z` เฉพาะเมื่อ `Dimension == 3D`
    - แสดง `Metric`, `Feature`, `Jitter` เฉพาะเมื่อ `Kind == Worley` (หรือ `Grunge` หากใช้)
    - แสดง `Octaves`, `Lacunarity`, `Persistence` เมื่อ `Fractal != Single` หรือ pattern ที่ใช้หลาย octave
    - แสดง `Color A` / `Color B` swatches เฉพาะเมื่อ `ColorMode == ColorRamp`
  - Controls อื่นๆ: `Scale`, `Offset X / Y`, `Seed` + ปุ่มสุ่ม Seed (ใช้ Tabler icon ที่ตรวจแล้วว่ามีใน `assets/icons/tabler/outline/`), `Tileable` toggle, `Invert` toggle, `Warp Strength`, `Contrast`, `Brightness`
- **Interaction & Undo Contract (`AGENTS.md` §2.9):**
  - การลาก slider / color / scrubbing ต้องใช้ `ActiveModalOp::PayloadEdit` (`invoke_payload_edit` -> `modal_update_payload` -> `modal_confirm` / `modal_cancel`) เพื่อ live preview ลื่นและบันทึก Undo เพียง 1 step เมื่อปล่อยเมาส์ (หรือยกเลิกสะอาดเมื่อกด `Escape`)
  - ช่อง parameter ที่ถูกสายไฟขับค่าอยู่ (driven) ต้องแสดงสถานะ driven และไม่ให้ slider ขัดแย้งกับสายที่ต่อ
- **Place & Search (`place_search.rs`, `bar.rs`):**
  - ค้นหาได้จากคำว่า `"noise"`, `"perlin"`, `"simplex"`, `"voronoi"`, `"worley"`, `"clouds"`, `"marble"`, `"wood"`, `"grunge"`

### Exit Criteria & Verification Commands
```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
**Manual GUI Check:**
1. วาง Noise Node จากเมนู/ค้นหา, สลับ `2D` <-> `3D` และปรับ `Z`
2. ทดสอบเปิด/ปิด `Tileable`, ทดลองครบทั้ง basis และ patterns (`Clouds`, `Marble`, `Wood`, `Grunge`)
3. ลาก slider แบบ live preview แล้วตรวจว่า Undo/Redo กลับมาเป็น 1 step
4. ต่อสายเข้า `ImageOutput` และทดสอบต่อ `Image` input เพื่อเช็กขนาดและ External Warp
5. เซฟเป็น `.duckx` แล้วปิด-เปิดไฟล์ใหม่เพื่อยืนยันค่าทุกช่องครบถ้วน

---

## 7. Phase 6 — GPU Compute Backend (`wgpu` WGSL + Automatic CPU Fallback) (`crates/duckx-noise`)

### Goal
เพิ่ม `GpuBackend` ด้วย `wgpu` compute shaders (WGSL) และ `AutoBackend` ที่ fallback กลับไปใช้ `CpuBackend` อัตโนมัติในทุกกรณีที่ GPU ไม่พร้อม เพื่อเร่งความเร็วภาพความละเอียดสูงแบบ real-time โดยให้ผลตรงกับ CPU

### Target Files
- Modify:
  - `crates/duckx-noise/Cargo.toml` (เพิ่ม feature `gpu`, `wgpu`/`bytemuck`/`pollster`/`log`, และ `naga` dev-dep)
  - `crates/duckx-noise/src/lib.rs` (export `GpuBackend`, `AutoBackend`, `gpu_adapter`, `last_gpu_fallback`)
  - `crates/duckx-render/src/noise.rs` (เปลี่ยนจาก `CpuBackend` เป็น `AutoBackend`)
  - `ARCHITECTURE.md` & `README.md` (เพิ่มคำอธิบาย `crates/duckx-noise`)
- Create:
  - `crates/duckx-noise/src/gpu.rs`
  - `crates/duckx-noise/src/shaders/common.wgsl`
  - `crates/duckx-noise/src/shaders/basis.wgsl`
  - `crates/duckx-noise/src/shaders/patterns.wgsl`
  - `crates/duckx-noise/src/shaders/noise_main.wgsl`

### Requirements
- **Flat Storage Buffers:** จัดเก็บ image input/output ใน flat `u32` / packed RGBA8 storage buffers (`@workgroup_size(16, 16)`) เพื่อเลี่ยงปัญหา texture row-pitch padding บน DX12 / Vulkan (ตามแนวทาง `crates/duckx-dof/src/gpu.rs`)
- **Lifecycle & Fallback Guarantees:**
  - สร้าง `Device`, `Queue`, และ Compute Pipelines เพียงครั้งเดียวต่อ process ด้วย `OnceLock`
  - เลือก hardware adapter เป็นหลัก (Vulkan -> DX12 -> Metal); ข้าม software adapter เว้นแต่ตั้ง `DUCKX_NOISE_GPU=software`
  - รองรับ `DUCKX_NOISE_GPU=off` เพื่อบังคับใช้ `CpuBackend`
  - Fallback ไป `CpuBackend` อัตโนมัติ (ไม่ fail render) เมื่อ: ไม่มี adapter, ขนาดภาพเกิน adapter limits, out of memory, validation error, device lost, timeout, หรือ panic (`catch_unwind`) พร้อมเก็บเหตุผลไว้ใน `last_gpu_fallback()`
  - ตรวจ `cancel.load(Ordering::Relaxed)` ก่อน dispatch และก่อน readback
- **Algorithmic Parity:** WGSL hash, lattice gradients, Worley search, fractal period scaling, และ warp sampling ต้องใช้สูตรเดียวกับฝั่ง CPU เพื่อไม่ให้ภาพ CPU กับ GPU เพี้ยนต่างกัน

### Exit Criteria & Verification Commands
- **Naga Offline Validation Test:** ตรวจ WGSL shaders ด้วย `naga` (validation flags ครบ) และทดสอบแปลเป็น SPIR-V, HLSL SM 5.1/6.0, และ MSL
- **CPU-vs-GPU Parity Test:** เทียบผลลัพธ์พิกเซลระหว่าง `CpuBackend` และ `GpuBackend` บนทุก `NoiseKind`, `NoiseDimension` (`D2` / `D3`), `Tileable`, `FractalMode`, self/external `Warp`, และ `NoiseColorMode` (tolerance สูงสุด `<= 1..2` ต่อช่องสีจากความต่าง floating-point rounding)
```powershell
cargo test -p duckx-noise
cargo test -p duckx-noise --no-default-features
cargo test -p duckx-cli --no-default-features
cargo clippy -p duckx-noise --no-deps --all-targets -- -D warnings
cargo clippy -p duckx-noise --no-default-features --no-deps --all-targets -- -D warnings
```

---

## 8. Reviewer Audit Checklist (เกณฑ์ตรวจงานหลังทำเสร็จ)

ใช้รายการนี้ตรวจงานหลังผู้พัฒนาทำครบหรือจบแต่ละ Phase:

### A. Clean-Room & Licensing
- [ ] ไม่มีโค้ด, ชื่อตัวแปรเฉพาะเจาะจง, หรือโครงสร้างไฟล์ที่คัดลอก/port มาจาก `storytold/texturecraft` หรือ noise crate ภายนอก
- [ ] `crates/duckx-noise/Cargo.toml` ใช้ `[lints] workspace = true` (`unsafe_code = "deny"`) และไม่มี `unsafe` ในทุกไฟล์
- [ ] ไม่มีการเพิ่ม external crate นอกแผนโดยไม่จำเป็น; หากมี dependency ใหม่ต้องอัปเดต `Cargo.lock` และ `THIRD_PARTY_NOTICES.md`

### B. Math & Visual Correctness (`duckx-noise`)
- [ ] รองรับทั้ง `eval_2d` / `eval_3d` (standalone API) และ image rendering ครบทั้ง `Value`, `Perlin`, `Simplex`, `Worley`, `Clouds`, `Marble`, `Wood`, `Grunge`
- [ ] ค่าที่คำนวณ deterministic 100% บน seed เดิมและไม่มี `NaN`/`Inf` แม้ใส่อินพุตสุดโต่ง (`scale=0`, `octaves=0`, `z=NaN`)
- [ ] เมื่อเปิด `tileable = true`: ขอบซ้าย-ขวา, บน-ล่าง (และ Z=0 กับ Z=1 ใน 3D) ต่อเนื่องไร้รอยต่อจริง รวมถึงในโหมด Multi-Octave Fractal, Worley, Simplex, Self-Warp, และ Patterns
- [ ] ยกเลิกงานผ่าน `&AtomicBool` ได้จริงระหว่างการ render

### C. Architecture & Workspace Boundaries (`AGENTS.md`)
- [ ] `crates/duckx-noise` และ `crates/duckx-core` ไม่มี UI dependency (`gpui*`) และ `duckx-core` ไม่พึ่ง `wgpu`
- [ ] `duckx-app-desktop` ไม่เรียก `Session::document_mut()` เพื่อแก้ไข noise params — ทุกการลากใช้ `ActiveModalOp::PayloadEdit`
- [ ] ไม่มี flag soup เพิ่มบน `Editor`; สถานะทั้งหมดอยู่ใน `NodeParams::Noise` และ `ActiveModalOp`
- [ ] ไอคอนที่ใช้ทั้งหมดเป็น Tabler Icons จาก `assets/icons/tabler/` และไม่มีไฟล์ SVG/icon ถูก commit เข้า git

### D. Persistence & Preview Parity (`duckx-core` + `duckx-render`)
- [ ] เซฟและโหลด `.duckx` v2 (round-trip) แล้วค่า `NodeParams::Noise` และสายไฟ (`wires.json`) อยู่ครบทุก field; `io_v2.rs` ยังคงใช้ `#[serde(deny_unknown_fields)]`
- [ ] ไฟล์ `.duckx` เก่าที่ไม่มี `Noise` node ยังเปิดได้ปกติไม่ error
- [ ] Preview resolution (25%/50%/75%/LongEdge) ลดเฉพาะจำนวนพิกเซล output แต่คง UV `[0, 1)` เดิม ลวดลายไม่ซูมเพี้ยนเทียบกับ Full-Res

### E. Headless CLI / MCP Parity (`AGENTS.md` §2.11)
- [ ] `duckx-core/src/{schema.rs,command.rs,lint.rs}` และ `duckx-cli/src/{lib.rs,schema_cmd.rs,mcp.rs}` รองรับ `Noise` node ครบถ้วน
- [ ] อัปเดต `.agents/skills/duckx-headless/SKILL.md` เรียบร้อย
- [ ] ผ่านทั้ง `cargo test -p duckx-cli`, `cargo test -p duckx-cli --no-default-features`, และ `cargo clippy` ทั้ง 2 แบบโดยไร้ warning

### F. GPU Compute & Fallback Safety (Phase 6)
- [ ] WGSL shaders ผ่าน `naga` validation และ translate เป็น SPIR-V, HLSL, MSL ได้ครบ
- [ ] CPU-vs-GPU parity test ผ่านในทุกโหมด (tolerance `<= 2/255`)
- [ ] ทดสอบ `DUCKX_NOISE_GPU=off` และกรณีไม่มี adapter/เกิน limit แล้ว fallback กลับ `CpuBackend` ได้อย่างปลอดภัยไม่ crash
- [ ] `cargo test -p duckx-noise --no-default-features` ยังคอมไพล์และรัน CPU-only ผ่านสะอาด
