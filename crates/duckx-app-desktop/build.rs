//! Embed the Duckx application icon into the Windows executable.
//!
//! GPUI loads icon resource id 1 from the module (`LoadImageW` with
//! `MAKEINTRESOURCE(1)`). That is the id `winresource` writes for `icon.ico`,
//! so Explorer, the taskbar, and the window class all pick up the same mark.

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let icon = std::path::Path::new(&manifest_dir).join("../../assets/icons/duckx/icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if !icon.is_file() {
        panic!("Duckx app icon not found at {}", icon.display());
    }
    let icon = icon.to_str().expect("Duckx icon path must be valid UTF-8");

    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(icon)
        .set("ProductName", "Duckx Canvas")
        .set("FileDescription", "Duckx Canvas");
    resource
        .compile()
        .expect("failed to embed the Duckx Windows icon");
}
