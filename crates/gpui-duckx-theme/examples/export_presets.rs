//! Regenerates the Duckx Light / Duckx Dark preset files from the code base tokens.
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
