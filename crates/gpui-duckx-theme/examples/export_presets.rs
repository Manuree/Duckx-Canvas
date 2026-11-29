//! Overwrites `assets/themes/duckx-light.json` and `duckx-dark.json` from the Rust
//! token constructors. The app does not need this: every `assets/themes/*.json`
//! is already a built-in theme. Running it discards edits in those two files.
//!
//! `cargo run -p gpui-duckx-theme --example export_presets`

use std::path::PathBuf;

use gpui_duckx_theme::{Theme, save_theme_file};

fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes");
    for (file, theme) in [
        ("duckx-light.json", Theme::duckx_light()),
        ("duckx-dark.json", Theme::duckx_dark()),
    ] {
        let path = dir.join(file);
        save_theme_file(&theme, &path)?;
        println!("wrote {}", path.display());
    }
    Ok(())
}
