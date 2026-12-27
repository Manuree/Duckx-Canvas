//! Sandboxed lightweight WebAssembly (`wasmi`) image filter runner (Task 11).
//!
//! Pure-compute sandbox: zero WASI, zero filesystem, zero network imports, and strict fuel
//! metering so untrusted `.wasm` filters cannot hang or escape memory.

/// Maximum supported Wasm filter dimension on either axis.
pub const MAX_WASM_DIM: u32 = 8192;

/// Linear Memory ABI:
/// - Export `memory` (required)
/// - Optional export `alloc(byte_len: i32) -> i32` (defaults to offset `0` if absent)
/// - Export `<entry_point>(ptr: i32, width: i32, height: i32, p0: f32, p1: f32, p2: f32, p3: f32) -> i32`
#[cfg(feature = "wasm-plugins")]
#[allow(clippy::too_many_arguments)]
pub fn eval_wasm_filter(
    wasm_bytes: &[u8],
    entry_point: &str,
    width: u32,
    height: u32,
    rgba_in: &[u8],
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
) -> Result<Vec<u8>, String> {
    use wasmi::{Config, Engine, Linker, Module, Store};

    if width == 0 || height == 0 || width > MAX_WASM_DIM || height > MAX_WASM_DIM {
        return Err(format!(
            "Wasm filter dimensions {width}x{height} out of range (1..={MAX_WASM_DIM})"
        ));
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "Wasm filter buffer size overflow".to_string())?;
    if rgba_in.len() != byte_len {
        return Err(format!(
            "Wasm filter expected {byte_len} RGBA bytes, got {}",
            rgba_in.len()
        ));
    }

    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    let engine = Engine::new(&cfg);
    let module = Module::new(&engine, wasm_bytes)
        .map_err(|e| format!("Invalid Wasm module: {e}"))?;
    let mut store = Store::new(&engine, ());
    let fuel_budget = (byte_len as u64)
        .saturating_mul(200)
        .clamp(100_000, 500_000_000);
    store
        .set_fuel(fuel_budget)
        .map_err(|e| format!("Failed setting Wasm fuel: {e}"))?;

    let linker = Linker::new(&engine);
    let instance = linker
        .instantiate(&mut store, &module)
        .and_then(|pre| pre.start(&mut store))
        .map_err(|e| format!("Failed instantiating Wasm module: {e}"))?;

    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| "Wasm module must export `memory`".to_string())?;

    let ptr: usize = if let Ok(alloc) = instance.get_typed_func::<i32, i32>(&store, "alloc") {
        let p = alloc
            .call(&mut store, byte_len as i32)
            .map_err(|e| format!("Wasm `alloc` failed: {e}"))?;
        if p < 0 {
            return Err("Wasm `alloc` returned negative pointer".to_string());
        }
        p as usize
    } else {
        0
    };

    let required_bytes = ptr
        .checked_add(byte_len)
        .ok_or_else(|| "Wasm pointer overflow".to_string())?;
    let current_bytes = memory.data_size(&store);
    if current_bytes < required_bytes {
        let needed_pages = (required_bytes - current_bytes).div_ceil(65536) as u64;
        memory
            .grow(&mut store, needed_pages)
            .map_err(|e| format!("Failed growing Wasm linear memory: {e}"))?;
    }

    memory
        .write(&mut store, ptr, rgba_in)
        .map_err(|e| format!("Failed writing pixels into Wasm memory: {e}"))?;

    let ep = if entry_point.trim().is_empty() {
        "process_rgba"
    } else {
        entry_point.trim()
    };
    let func = instance
        .get_typed_func::<(i32, i32, i32, f32, f32, f32, f32), i32>(&store, ep)
        .map_err(|e| {
            format!(
                "Wasm module must export `{ep}(ptr: i32, w: i32, h: i32, p0..p3: f32) -> i32`: {e}"
            )
        })?;
    let status = func
        .call(&mut store, (ptr as i32, width as i32, height as i32, p0, p1, p2, p3))
        .map_err(|e| format!("Wasm execution failed: {e}"))?;
    if status != 0 {
        return Err(format!("Wasm filter `{ep}` returned error code {status}"));
    }

    let mut out = vec![0u8; byte_len];
    memory
        .read(&store, ptr, &mut out)
        .map_err(|e| format!("Failed reading pixels from Wasm memory: {e}"))?;
    Ok(out)
}

#[cfg(not(feature = "wasm-plugins"))]
#[allow(clippy::too_many_arguments)]
pub fn eval_wasm_filter(
    _wasm_bytes: &[u8],
    _entry_point: &str,
    _width: u32,
    _height: u32,
    _rgba_in: &[u8],
    _p0: f32,
    _p1: f32,
    _p2: f32,
    _p3: f32,
) -> Result<Vec<u8>, String> {
    Err("Wasm filters require the `wasm-plugins` feature on `duckx-render`".to_string())
}

#[cfg(all(test, feature = "wasm-plugins"))]
mod tests {
    use super::*;

    /// Hand-assembled valid Wasm module exporting:
    /// - `memory` (1 page)
    /// - `process_rgba(ptr, w, h, p0, p1, p2, p3) -> i32` that inverts byte[ptr] (R = 255 - R)
    ///   and returns 0.
    const INVERT_FIRST_PIXEL_WASM: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, // magic
        0x01, 0x00, 0x00, 0x00, // version 1
        // Type section (id=1): (i32,i32,i32,f32,f32,f32,f32) -> i32
        0x01, 0x0c, 0x01, 0x60, 0x07, 0x7f, 0x7f, 0x7f, 0x7d, 0x7d, 0x7d, 0x7d, 0x01, 0x7f,
        // Function section (id=3): func 0 uses type 0
        0x03, 0x02, 0x01, 0x00,
        // Memory section (id=5): 1 page min
        0x05, 0x03, 0x01, 0x00, 0x01,
        // Export section (id=7): "memory", "process_rgba"
        0x07, 0x19, 0x02,
        0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
        0x0c, b'p', b'r', b'o', b'c', b'e', b's', b's', b'_', b'r', b'g', b'b', b'a', 0x00, 0x00,
        // Code section (id=10): section_len=20 (0x14), body_len=18 (0x12)
        // local_decl=0x00, local.get 0 (2), i32.const 255 (3), local.get 0 (2),
        // i32.load8_u 0 0 (3), i32.sub (1), i32.store8 0 0 (3), i32.const 0 (2), end (1) => 18 bytes
        0x0a, 0x14, 0x01, 0x12, 0x00,
        0x20, 0x00,
        0x41, 0xff, 0x01,
        0x20, 0x00,
        0x2d, 0x00, 0x00,
        0x6b,
        0x3a, 0x00, 0x00,
        0x41, 0x00,
        0x0b,
    ];

    /// Hand-assembled valid Wasm module with an infinite loop to verify fuel exhaustion.
    const INFINITE_LOOP_WASM: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d,
        0x01, 0x00, 0x00, 0x00,
        0x01, 0x0c, 0x01, 0x60, 0x07, 0x7f, 0x7f, 0x7f, 0x7d, 0x7d, 0x7d, 0x7d, 0x01, 0x7f,
        0x03, 0x02, 0x01, 0x00,
        0x05, 0x03, 0x01, 0x00, 0x01,
        0x07, 0x19, 0x02,
        0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
        0x0c, b'p', b'r', b'o', b'c', b'e', b's', b's', b'_', b'r', b'g', b'b', b'a', 0x00, 0x00,
        // section_len=11 (0x0b), body_len=9 (0x09): loop (void) br 0 end i32.const 0 end
        0x0a, 0x0b, 0x01, 0x09, 0x00,
        0x03, 0x40,
        0x0c, 0x00,
        0x0b,
        0x41, 0x00,
        0x0b,
    ];

    #[test]
    fn wasmi_inverts_pixel_and_enforces_fuel_limit() {
        let input = vec![10u8, 20, 30, 255];
        let out = eval_wasm_filter(
            INVERT_FIRST_PIXEL_WASM,
            "process_rgba",
            1,
            1,
            &input,
            0.0,
            0.0,
            0.0,
            0.0,
        )
        .unwrap();
        assert_eq!(out, vec![245, 20, 30, 255]);

        let err = eval_wasm_filter(
            INFINITE_LOOP_WASM,
            "process_rgba",
            1,
            1,
            &input,
            0.0,
            0.0,
            0.0,
            0.0,
        )
        .unwrap_err();
        assert!(err.to_lowercase().contains("fuel"), "unexpected err: {err}");
    }
}
