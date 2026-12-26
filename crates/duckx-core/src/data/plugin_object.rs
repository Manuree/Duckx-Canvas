//! Custom canvas object payload defined by Python add-ons (`duckx.Object`).
//!
//! Stores the authored `type_id`, dimensions, `param_defs`, `params`, and an optional
//! cached rendered asset (`PNG`/`SVG`) inside the `.duckx` package so documents stay
//! visible and exportable even when Python or the owning add-on is unavailable.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::AssetId;
use crate::data::node_payload::CustomNodeParamDef;
use crate::data::payload::MAX_CORNER_RADIUS;

/// Self-contained custom canvas object rendered by a `duckx.Object` Python add-on.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginObject {
    pub type_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub corner_radius: f32,
    pub content_scale: f32,
    pub param_defs: Vec<CustomNodeParamDef>,
    pub params: serde_json::Value,
    /// Optional cached rendered bitmap/SVG saved in the `.duckx` package.
    pub cached_asset: Option<AssetId>,
    /// Format tag of `cached_asset` (e.g. `"svg"`, `"png"`, `"jpg"`, `"webp"`).
    pub cached_format: String,
}

impl Default for PluginObject {
    fn default() -> Self {
        Self::new("custom.object", "Plugin Object")
    }
}

impl PluginObject {
    pub const MIN_WIDTH: f32 = 24.0;
    pub const MIN_HEIGHT: f32 = 24.0;
    pub const DEFAULT_WIDTH: f32 = 240.0;
    pub const DEFAULT_HEIGHT: f32 = 120.0;

    pub fn new(type_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            type_id: type_id.into(),
            plugin_id: String::new(),
            plugin_name: String::new(),
            title: title.into(),
            width: Self::DEFAULT_WIDTH,
            height: Self::DEFAULT_HEIGHT,
            corner_radius: 0.0,
            content_scale: 1.0,
            param_defs: Vec::new(),
            params: serde_json::Value::Object(serde_json::Map::new()),
            cached_asset: None,
            cached_format: String::new(),
        }
    }

    pub fn set_frame_size(&mut self, width: f32, height: f32) {
        self.width = width.max(Self::MIN_WIDTH);
        self.height = height.max(Self::MIN_HEIGHT);
    }

    pub fn scale_metrics(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.corner_radius = (self.corner_radius * factor).clamp(0.0, MAX_CORNER_RADIUS);
        self.content_scale = (self.content_scale * factor).clamp(0.25, 4.0);
    }

    /// Deterministic hash of all inputs that affect `duckx.Object.render()`.
    pub fn render_hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.type_id.hash(&mut h);
        self.width.round().to_bits().hash(&mut h);
        self.height.round().to_bits().hash(&mut h);
        self.content_scale.to_bits().hash(&mut h);
        if let Ok(s) = serde_json::to_string(&self.params) {
            s.hash(&mut h);
        }
        h.finish()
    }

    /// Returns a readable label for placeholder/fallback display.
    pub fn display_title(&self) -> &str {
        let trimmed = self.title.trim();
        if trimmed.is_empty() {
            let tid = self.type_id.trim();
            if tid.is_empty() {
                "Plugin Object"
            } else {
                tid
            }
        } else {
            trimmed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_size_clamps_and_render_hash_tracks_params() {
        let mut obj = PluginObject::new("demo.card", "Demo Card");
        obj.set_frame_size(4.0, 10.0);
        assert_eq!(obj.width, PluginObject::MIN_WIDTH);
        assert_eq!(obj.height, PluginObject::MIN_HEIGHT);

        let h1 = obj.render_hash();
        obj.params = serde_json::json!({ "label": "Hi" });
        let h2 = obj.render_hash();
        assert_ne!(h1, h2);

        obj.scale_metrics(2.0);
        assert_eq!(obj.content_scale, 2.0);
    }
}
