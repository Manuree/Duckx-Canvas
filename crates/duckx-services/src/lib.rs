//! Headless domain services for Duckx Canvas (CLI, Python plugins, and Desktop).
//!
//! Zero GPUI or windowing dependency. Services are feature-gated (`ai`, `ocr`, `copy-files`).

pub mod models;
pub mod presets;

#[cfg(feature = "ai")]
pub mod ai;
#[cfg(feature = "copy-files")]
pub mod copy_files_scan;
#[cfg(feature = "ocr")]
pub mod ocr;
#[cfg(feature = "plugins")]
pub mod plugins;
