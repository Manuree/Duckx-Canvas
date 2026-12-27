//! Declarative UI extension schemas for Python add-ons (Task 9).
//!
//! Enables add-ons to declare Floating Island Panels, Toolbar Tools, compact ObjectBar items,
//! Context Menu items, Modal dialogs, and Keybindings without touching GPUI directly.

use serde::{Deserialize, Serialize};

/// Declarative widget node inside a plugin panel, modal, or ObjectBar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginUiWidget {
    Label {
        text: String,
        #[serde(default)]
        muted: bool,
    },
    Button {
        action_id: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
    },
    Toggle {
        key: String,
        label: String,
        #[serde(default)]
        default: bool,
    },
    Number {
        key: String,
        #[serde(default)]
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default)]
        min: f32,
        #[serde(default = "default_num_max")]
        max: f32,
        #[serde(default = "default_num_step")]
        step: f32,
        #[serde(default)]
        integer: bool,
        #[serde(default)]
        default: f32,
    },
    Slider {
        key: String,
        label: String,
        #[serde(default)]
        min: f32,
        #[serde(default = "default_num_max")]
        max: f32,
        #[serde(default = "default_num_step")]
        step: f32,
        #[serde(default)]
        default: f32,
    },
    TextInput {
        key: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        default: String,
    },
    Select {
        key: String,
        label: String,
        #[serde(default)]
        options: Vec<String>,
        #[serde(default)]
        default: String,
    },
    Color {
        key: String,
        label: String,
        #[serde(default = "default_color_hex")]
        default: String,
    },
    Divider,
    Row {
        #[serde(default)]
        children: Vec<PluginUiWidget>,
    },
    Section {
        title: String,
        #[serde(default)]
        collapsible: bool,
        #[serde(default)]
        children: Vec<PluginUiWidget>,
    },
}

fn default_num_max() -> f32 {
    100.0
}

fn default_num_step() -> f32 {
    1.0
}

fn default_color_hex() -> String {
    "#3b82f6".to_string()
}

/// Floating Island Panel declared by an add-on (`duckx.Panel`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginPanelSchema {
    pub id: String,
    pub title: String,
    #[serde(default = "default_ui_icon")]
    pub icon: String,
    /// `"left"`, `"right"`, or `"floating"`.
    #[serde(default = "default_panel_side")]
    pub side: String,
    #[serde(default = "default_panel_width")]
    pub width: f32,
    #[serde(default)]
    pub widgets: Vec<PluginUiWidget>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_ui_icon() -> String {
    "puzzle".to_string()
}

fn default_panel_side() -> String {
    "right".to_string()
}

fn default_panel_width() -> f32 {
    260.0
}

/// Toolbar Tool declared by an add-on (`duckx.UiTool`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginToolbarToolSchema {
    pub id: String,
    pub title: String,
    #[serde(default = "default_ui_icon")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    /// `"action"`, `"click_canvas"`, or `"box_draft"`.
    #[serde(default = "default_tool_mode")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_tool_mode() -> String {
    "action".to_string()
}

/// Contextual ObjectBar extension declared by an add-on (`duckx.ObjectBarWidget`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginObjectBarSchema {
    pub id: String,
    #[serde(default)]
    pub target_kinds: Vec<String>,
    #[serde(default)]
    pub items: Vec<PluginUiWidget>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

/// Context Menu entry declared by an add-on (`duckx.MenuItem`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContextMenuSchema {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// `"canvas"`, `"object"`, `"selection"`, `"image"`, or `"node"`.
    #[serde(default = "default_menu_target")]
    pub target: String,
    #[serde(default)]
    pub target_kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submenu: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_menu_target() -> String {
    "canvas".to_string()
}

/// Modal dialog declared by an add-on (`duckx.Modal`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginModalSchema {
    pub id: String,
    pub title: String,
    #[serde(default = "default_modal_width")]
    pub width: f32,
    #[serde(default = "default_confirm_label")]
    pub confirm_label: String,
    #[serde(default = "default_cancel_label")]
    pub cancel_label: String,
    #[serde(default)]
    pub widgets: Vec<PluginUiWidget>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_modal_width() -> f32 {
    380.0
}

fn default_confirm_label() -> String {
    "Apply".to_string()
}

fn default_cancel_label() -> String {
    "Cancel".to_string()
}

/// Keybinding declared by an add-on (`duckx.Keybinding`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginKeybindingSchema {
    pub id: String,
    pub keystroke: String,
    pub action_id: String,
    #[serde(default)]
    pub description: String,
    /// `"always"`, `"selection"`, or `"canvas"`.
    #[serde(default = "default_key_when")]
    pub when: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugin_id: String,
}

fn default_key_when() -> String {
    "canvas".to_string()
}

/// All declarative UI extensions registered by one or more add-ons.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginUiExtensionBundle {
    #[serde(default)]
    pub panels: Vec<PluginPanelSchema>,
    #[serde(default)]
    pub toolbar_tools: Vec<PluginToolbarToolSchema>,
    #[serde(default)]
    pub object_bar_items: Vec<PluginObjectBarSchema>,
    #[serde(default)]
    pub context_menu_items: Vec<PluginContextMenuSchema>,
    #[serde(default)]
    pub modals: Vec<PluginModalSchema>,
    #[serde(default)]
    pub keybindings: Vec<PluginKeybindingSchema>,
}

impl PluginUiExtensionBundle {
    pub fn is_empty(&self) -> bool {
        self.panels.is_empty()
            && self.toolbar_tools.is_empty()
            && self.object_bar_items.is_empty()
            && self.context_menu_items.is_empty()
            && self.modals.is_empty()
            && self.keybindings.is_empty()
    }

    pub fn extend(&mut self, other: &Self) {
        self.panels.extend(other.panels.iter().cloned());
        self.toolbar_tools.extend(other.toolbar_tools.iter().cloned());
        self.object_bar_items
            .extend(other.object_bar_items.iter().cloned());
        self.context_menu_items
            .extend(other.context_menu_items.iter().cloned());
        self.modals.extend(other.modals.iter().cloned());
        self.keybindings.extend(other.keybindings.iter().cloned());
    }

    pub fn filter_for_plugin(&self, plugin_id: &str) -> Self {
        let eq = |id: &str| id.eq_ignore_ascii_case(plugin_id);
        Self {
            panels: self.panels.iter().filter(|x| eq(&x.plugin_id)).cloned().collect(),
            toolbar_tools: self
                .toolbar_tools
                .iter()
                .filter(|x| eq(&x.plugin_id))
                .cloned()
                .collect(),
            object_bar_items: self
                .object_bar_items
                .iter()
                .filter(|x| eq(&x.plugin_id))
                .cloned()
                .collect(),
            context_menu_items: self
                .context_menu_items
                .iter()
                .filter(|x| eq(&x.plugin_id))
                .cloned()
                .collect(),
            modals: self.modals.iter().filter(|x| eq(&x.plugin_id)).cloned().collect(),
            keybindings: self
                .keybindings
                .iter()
                .filter(|x| eq(&x.plugin_id))
                .cloned()
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_schema_round_trips_serde_json() {
        let bundle = PluginUiExtensionBundle {
            panels: vec![PluginPanelSchema {
                id: "demo.panel".into(),
                title: "Demo".into(),
                icon: "puzzle".into(),
                side: "right".into(),
                width: 260.0,
                widgets: vec![
                    PluginUiWidget::Label {
                        text: "Hi".into(),
                        muted: false,
                    },
                    PluginUiWidget::Button {
                        action_id: "go".into(),
                        label: "Run".into(),
                        icon: Some("player-play".into()),
                        variant: None,
                    },
                ],
                plugin_id: "demo".into(),
            }],
            ..Default::default()
        };
        let raw = serde_json::to_string(&bundle).unwrap();
        let back: PluginUiExtensionBundle = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, bundle);
    }

    #[test]
    fn python_worker_registers_all_ui_extensions_and_runs_ui_event() {
        let Ok(interp) = crate::plugins::detect_python(None) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("duckx-ui-ext-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugins_dir = dir.join("plugins");
        let runtime_dir = dir.join("runtime");
        let models_dir = dir.join("models");
        std::fs::create_dir_all(&plugins_dir).unwrap();
        std::fs::write(
            plugins_dir.join("ui_demo.py"),
            r#"
import duckx

duckx_info = {"id": "test.ui_demo", "name": "UI Demo", "version": (1, 0, 0)}

class DemoPanel(duckx.Panel):
    id = "test.panel"
    title = "Demo Panel"
    widgets = [
        duckx.ui.Label("Hello"),
        duckx.ui.Button("stamp", "Stamp", icon="plus", variant="primary"),
    ]
    def on_event(self, ctx, event=None):
        ctx.add_text("from-panel", name="PanelStamp")
        return {
            "toast": {"kind": "success", "message": "Stamped!"},
            "update_widgets": [duckx.ui.Label("Done!")],
        }

class DemoTool(duckx.UiTool):
    id = "test.tool"
    title = "Demo Tool"
    mode = "click_canvas"

class DemoBar(duckx.ObjectBarWidget):
    id = "test.bar"
    target_kinds = ("*",)
    items = [duckx.ui.Button("ping", "Ping", icon="bolt")]

class DemoMenu(duckx.MenuItem):
    id = "test.menu"
    label = "Demo Menu"
    target = "canvas"

class DemoModal(duckx.Modal):
    id = "test.modal"
    title = "Demo Modal"
    widgets = [duckx.ui.Label("Modal Body")]

class DemoKey(duckx.Keybinding):
    id = "test.key"
    keystroke = "ctrl-shift-k"
    action_id = "stamp"
    when = "canvas"

def main(addon: duckx.Addon):
    addon.add(DemoPanel, DemoTool, DemoBar, DemoMenu, DemoModal, DemoKey)
"#,
        )
        .unwrap();

        let cfg = crate::plugins::PluginConfig::default();
        let plugins = crate::plugins::discover_plugins(&plugins_dir, &cfg);
        let mut worker =
            crate::plugins::PythonWorker::start_with_dirs(&interp, &runtime_dir, &models_dir, 1)
                .unwrap();
        let sync = worker
            .sync_plugins(&plugins, &models_dir, &std::collections::BTreeMap::new(), 1)
            .unwrap();
        assert!(sync.errors.is_empty(), "errors: {:?}", sync.errors);
        assert_eq!(sync.ui.panels.len(), 1);
        assert_eq!(sync.ui.toolbar_tools.len(), 1);
        assert_eq!(sync.ui.object_bar_items.len(), 1);
        assert_eq!(sync.ui.context_menu_items.len(), 1);
        assert_eq!(sync.ui.modals.len(), 1);
        assert_eq!(sync.ui.keybindings.len(), 1);

        let snap = duckx_core::build_session_snapshot(
            &duckx_core::Session::new(duckx_core::Vec2::new(800.0, 600.0)),
            true,
        );
        let res = worker
            .execute_with_doc(
                "ui_event",
                "test.panel",
                serde_json::json!({ "event": { "action_id": "stamp" } }),
                serde_json::json!({}),
                Some(snap),
                None,
                |_| {},
            )
            .unwrap();
        worker.shutdown();
        assert_eq!(res.commands.len(), 1);
        assert_eq!(res.outputs["toast"]["message"], "Stamped!");
        assert_eq!(res.outputs["update_widgets"][0]["text"], "Done!");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
