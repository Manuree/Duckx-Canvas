//! Core-agnostic Settings → Models & Add-ons panel (`DESIGN.md` §9.2).
//!
//! Covers local AI weights & VRAM cache controls, Blender-style Python Add-ons
//! (`.py` / `.zip` / folder install, enable/disable switches, Python runtime
//! config), default tool backend routing, and reusable Node Graph Workflow
//! Presets — using strictly `Theme`/`Density` tokens, Tabler icons, and the
//! Nested Curves Frame System (`Frame::medium()` cards inside `Modal`'s
//! `Frame::large()`).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, IntoElement, ParentElement, SharedString, Styled, Window, div, px};
use gpui_duckx_primitives::{
    Badge, Button, ButtonSize, Column, Divider, Dropdown, DropdownItem, DropdownOption, Frame,
    NumberInput, Row, SegmentedControl, SegmentedOption, SurfaceKind, Switch, Text,
    TextInput, resolve_theme,
};
use gpui_duckx_theme::{Density, Theme};

/// Sub-section inside Settings → Models & Add-ons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelsPluginsSection {
    #[default]
    Models,
    Addons,
    ToolsPresets,
}

impl ModelsPluginsSection {
    pub const ALL: [Self; 3] = [Self::Models, Self::Addons, Self::ToolsPresets];

    pub fn id(self) -> &'static str {
        match self {
            Self::Models => "models",
            Self::Addons => "addons",
            Self::ToolsPresets => "tools-presets",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Models => "Models & VRAM",
            Self::Addons => "Add-ons",
            Self::ToolsPresets => "Tools & Presets",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "addons" => Self::Addons,
            "tools-presets" => Self::ToolsPresets,
            _ => Self::Models,
        }
    }
}

/// One discovered local model file row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntryProps {
    pub id: SharedString,
    pub category: SharedString,
    pub category_label: SharedString,
    pub name: SharedString,
    pub relative_path: SharedString,
    pub extension: SharedString,
    pub size_label: SharedString,
    pub from_extra_path: bool,
}

/// One configured ComfyUI-style extra model directory row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraModelPathProps {
    pub category: SharedString,
    pub category_label: SharedString,
    pub path: SharedString,
}

/// One model currently warm in Python worker memory / VRAM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedVramModelProps {
    pub key: SharedString,
    pub backend: SharedString,
}

/// One installed Blender-style Python Add-on row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledAddonProps {
    pub id: SharedString,
    pub name: SharedString,
    pub version: SharedString,
    pub category: SharedString,
    pub author: SharedString,
    pub description: SharedString,
    pub enabled: bool,
    pub is_builtin: bool,
    pub is_single_file: bool,
    pub node_names: Vec<SharedString>,
    pub tools: Vec<SharedString>,
}

/// One selectable backend target inside a tool routing dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolBindingOption {
    pub value: SharedString,
    pub label: SharedString,
    pub group: SharedString,
    pub description: Option<SharedString>,
    pub icon: SharedString,
}

/// Central tool routing row (e.g. Extract Text, Translate, Upscale, Remove BG).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolBindingProps {
    pub tool_id: SharedString,
    pub label: SharedString,
    pub description: SharedString,
    pub selected_value: SharedString,
    pub options: Vec<ToolBindingOption>,
}

/// One saved Node Graph Workflow Preset row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowPresetProps {
    pub id: SharedString,
    pub name: SharedString,
    pub description: SharedString,
    pub tool_id: Option<SharedString>,
    pub node_count: usize,
}

/// Display & draft state for Settings → Models & Add-ons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelsPluginsProps {
    pub active_section: ModelsPluginsSection,
    pub busy: bool,

    // Models & VRAM
    pub models_root_dir: SharedString,
    pub total_disk_label: SharedString,
    pub selected_category: SharedString,
    pub search_query: SharedString,
    pub models: Vec<ModelEntryProps>,
    pub extra_paths: Vec<ExtraModelPathProps>,
    pub extra_path_category: SharedString,
    pub extra_path_draft: SharedString,
    pub worker_running: bool,
    pub worker_label: SharedString,
    pub loaded_vram_models: Vec<LoadedVramModelProps>,

    // Add-ons
    pub plugins_dir: SharedString,
    pub builtin_plugins_dir: SharedString,
    pub external_plugins_dir: SharedString,
    pub builtin_checking: bool,
    pub builtin_updating: bool,
    pub builtin_update_available: bool,
    pub builtin_sync_label: SharedString,
    pub builtin_status_detail: SharedString,
    pub python_path: SharedString,
    pub max_loaded_models: u32,
    pub addons: Vec<InstalledAddonProps>,

    // Tools & Presets
    pub tool_bindings: Vec<ToolBindingProps>,
    pub presets: Vec<WorkflowPresetProps>,
    pub selected_canvas_nodes: usize,
    pub preset_name_draft: SharedString,
    pub preset_tool_draft: SharedString,
}

impl Default for ModelsPluginsProps {
    fn default() -> Self {
        Self {
            active_section: ModelsPluginsSection::Models,
            busy: false,
            models_root_dir: SharedString::default(),
            total_disk_label: "0 B".into(),
            selected_category: "all".into(),
            search_query: SharedString::default(),
            models: Vec::new(),
            extra_paths: Vec::new(),
            extra_path_category: "checkpoints".into(),
            extra_path_draft: SharedString::default(),
            worker_running: false,
            worker_label: "Idle (starts on demand)".into(),
            loaded_vram_models: Vec::new(),
            plugins_dir: SharedString::default(),
            builtin_plugins_dir: SharedString::default(),
            external_plugins_dir: SharedString::default(),
            builtin_checking: false,
            builtin_updating: false,
            builtin_update_available: false,
            builtin_sync_label: SharedString::default(),
            builtin_status_detail: SharedString::default(),
            python_path: SharedString::default(),
            max_loaded_models: 2,
            addons: Vec::new(),
            tool_bindings: Vec::new(),
            presets: Vec::new(),
            selected_canvas_nodes: 0,
            preset_name_draft: SharedString::default(),
            preset_tool_draft: SharedString::default(),
        }
    }
}

/// User interactions emitted by [`ModelsPluginsPanel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelsPluginsEvent {
    SelectSection(ModelsPluginsSection),

    // Models & VRAM
    RefreshModels,
    OpenModelsFolder,
    SelectCategory(SharedString),
    SearchChanged(String),
    DeleteLocalModel(SharedString),
    ExtraPathCategoryChanged(SharedString),
    ExtraPathDraftChanged(String),
    BrowseExtraPath,
    AddExtraPath,
    RemoveExtraPath {
        category: SharedString,
        path: SharedString,
    },
    RefreshWorkerStatus,
    UnloadAllVram,

    // Add-ons
    InstallAddonFromDisk,
    OpenPluginsFolder,
    OpenBuiltinPluginsFolder,
    OpenExternalPluginsFolder,
    CheckBuiltinUpdates,
    UpdateBuiltinAddons,
    ReloadAddons,
    CheckPython,
    PythonPathChanged(String),
    BrowsePythonPath,
    SetMaxLoadedModels(u32),
    ToggleAddon {
        id: SharedString,
        enabled: bool,
    },
    RemoveAddon(SharedString),

    // Tools & Presets
    SetToolBinding {
        tool_id: SharedString,
        value: SharedString,
    },
    PresetNameDraftChanged(String),
    PresetToolDraftChanged(SharedString),
    SaveSelectedNodesAsPreset,
    InsertPresetOnCanvas(SharedString),
    DeletePreset(SharedString),
}

pub type ModelsPluginsEventCallback = Rc<dyn Fn(ModelsPluginsEvent, &mut Window, &mut App)>;

const CATEGORY_FILTER_OPTIONS: &[(&str, &str)] = &[
    ("all", "All Categories"),
    ("ocr", "OCR"),
    ("checkpoints", "Checkpoints"),
    ("loras", "LoRAs"),
    ("upscale", "Upscale"),
    ("vlm", "Vision / VLM"),
    ("embeddings", "Embeddings"),
    ("custom", "Custom"),
];

const EXTRA_PATH_CATEGORIES: &[(&str, &str)] = &[
    ("checkpoints", "Checkpoints"),
    ("loras", "LoRAs"),
    ("upscale", "Upscale"),
    ("ocr", "OCR"),
    ("vlm", "Vision / VLM"),
    ("embeddings", "Embeddings"),
    ("custom", "Custom"),
];

const PRESET_TOOL_OPTIONS: &[(&str, &str)] = &[
    ("", "General Node Graph"),
    ("ocr", "Extract Text (OCR)"),
    ("upscale", "Upscale"),
    ("remove-bg", "Remove Background"),
    ("translate", "Translate"),
];

/// Settings → Models & Add-ons body panel.
#[derive(IntoElement)]
pub struct ModelsPluginsPanel {
    props: ModelsPluginsProps,
    on_event: Option<ModelsPluginsEventCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ModelsPluginsPanel {
    pub fn new(props: ModelsPluginsProps) -> Self {
        Self {
            props,
            on_event: None,
            theme: None,
            density: None,
        }
    }

    pub fn on_event(
        mut self,
        cb: impl Fn(ModelsPluginsEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(cb));
        self
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

fn build_tool_dropdown_items(options: &[ToolBindingOption]) -> Vec<DropdownItem> {
    let mut items = Vec::new();
    let mut last_group: Option<&str> = None;
    for opt in options {
        let g = opt.group.as_ref();
        if last_group != Some(g) {
            if last_group.is_some() {
                items.push(DropdownItem::separator());
            }
            if !g.is_empty() {
                items.push(DropdownItem::group(opt.group.clone()));
            }
            last_group = Some(g);
        }
        let mut dd_opt = DropdownOption::new(opt.value.clone(), opt.label.clone())
            .icon(opt.icon.clone());
        if let Some(ref desc) = opt.description {
            dd_opt = dd_opt.description(desc.clone());
        }
        items.push(DropdownItem::Option(dd_opt));
    }
    items
}

impl RenderOnce for ModelsPluginsPanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let props = self.props;
        let on_event = self.on_event;

        // ── Sub-section selector ──────────────────────────────────────────────
        let selected_idx = ModelsPluginsSection::ALL
            .iter()
            .position(|&s| s == props.active_section)
            .unwrap_or(0);
        let mut section_control = SegmentedControl::new(
            "mp-section-tabs",
            ModelsPluginsSection::ALL
                .iter()
                .map(|s| SegmentedOption::new(s.label()))
                .collect(),
            selected_idx,
        )
        .theme(theme.clone())
        .density(density);
        if let Some(ref cb) = on_event {
            let f = cb.clone();
            section_control = section_control.on_select(move |idx, w, cx| {
                let sec = ModelsPluginsSection::ALL
                    .get(idx)
                    .copied()
                    .unwrap_or(ModelsPluginsSection::Models);
                f(ModelsPluginsEvent::SelectSection(sec), w, cx);
            });
        }

        let mut root = Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .density(density)
            .child(section_control);

        match props.active_section {
            ModelsPluginsSection::Models => {
                root = root
                    .child(render_vram_card(&props, &on_event, &theme, density))
                    .child(render_local_models_card(&props, &on_event, &theme, density))
                    .child(render_extra_paths_card(&props, &on_event, &theme, density));
            }
            ModelsPluginsSection::Addons => {
                root = root
                    .child(render_python_env_card(&props, &on_event, &theme, density))
                    .child(render_builtin_addons_card(&props, &on_event, &theme, density))
                    .child(render_external_addons_card(&props, &on_event, &theme, density));
            }
            ModelsPluginsSection::ToolsPresets => {
                root = root
                    .child(render_tool_routing_card(&props, &on_event, &theme, density))
                    .child(render_presets_card(&props, &on_event, &theme, density));
            }
        }

        root
    }
}

// ── Section 1: Models & VRAM ─────────────────────────────────────────────────

fn render_vram_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let worker_badge = if props.worker_running {
        Badge::new("Running")
            .color(theme.status.success)
            .filled(true)
            .theme(theme.clone())
            .density(density)
    } else {
        Badge::new("Idle")
            .color(theme.text.muted)
            .filled(true)
            .theme(theme.clone())
            .density(density)
    };

    let mut refresh_btn = Button::icon_square("refresh")
        .id("mp-vram-refresh")
        .size(ButtonSize::Medium)
        .ghost()
        .disabled(props.busy)
        .tooltip("Refresh worker & VRAM status")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        refresh_btn =
            refresh_btn.on_click(move |w, cx| f(ModelsPluginsEvent::RefreshWorkerStatus, w, cx));
    }

    let mut unload_btn = Button::new("Unload All VRAM")
        .id("mp-vram-unload")
        .icon("trash")
        .size(ButtonSize::Medium)
        .disabled(props.busy || !props.worker_running)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        unload_btn = unload_btn.on_click(move |w, cx| f(ModelsPluginsEvent::UnloadAllVram, w, cx));
    }

    let header = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Worker & VRAM Cache")
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(worker_badge),
        )
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(refresh_btn)
                .child(unload_btn),
        );

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(
            Text::new(props.worker_label.clone())
                .sm()
                .secondary()
                .theme(theme.clone()),
        );

    if props.loaded_vram_models.is_empty() {
        card = card.child(
            Text::new("No models currently loaded in Python worker memory.")
                .sm()
                .muted()
                .theme(theme.clone()),
        );
    } else {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for item in &props.loaded_vram_models {
            card = card.child(
                Row::new()
                    .fill()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(item.key.clone())
                            .sm()
                            .mono()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Badge::new(item.backend.clone())
                            .mono()
                            .filled(true)
                            .theme(theme.clone())
                            .density(density),
                    ),
            );
        }
    }

    card
}

fn render_local_models_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let mut open_btn = Button::new("Open Folder")
        .id("mp-models-open-dir")
        .icon("folder-open")
        .size(ButtonSize::Medium)
        .ghost()
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        open_btn = open_btn.on_click(move |w, cx| f(ModelsPluginsEvent::OpenModelsFolder, w, cx));
    }

    let mut refresh_btn = Button::icon_square("refresh")
        .id("mp-models-refresh")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Rescan local models & extra paths")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        refresh_btn =
            refresh_btn.on_click(move |w, cx| f(ModelsPluginsEvent::RefreshModels, w, cx));
    }

    let header = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Local Models")
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!(
                        "{} · {}",
                        props.models.len(),
                        props.total_disk_label
                    ))
                    .mono()
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(open_btn)
                .child(refresh_btn),
        );

    let category_items: Vec<DropdownItem> = CATEGORY_FILTER_OPTIONS
        .iter()
        .map(|(id, label)| DropdownItem::Option(DropdownOption::new(*id, *label)))
        .collect();
    let mut category_dd = Dropdown::from_items(
        "mp-models-category",
        category_items,
        Some(props.selected_category.clone()),
    )
    .width(px(170.0))
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        category_dd =
            category_dd.on_select(move |cat, w, cx| f(ModelsPluginsEvent::SelectCategory(cat), w, cx));
    }

    let mut search_input = TextInput::new("mp-models-search", props.search_query.clone())
        .icon("search")
        .placeholder("Filter models by name or path…")
        .clearable(true)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        search_input =
            search_input.on_change(move |q, w, cx| f(ModelsPluginsEvent::SearchChanged(q), w, cx));
    }

    let filter_row = Row::new()
        .fill()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(category_dd)
        .child(div().flex_1().min_w_0().child(search_input));

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(
            Text::new(props.models_root_dir.clone())
                .sm()
                .mono()
                .muted()
                .theme(theme.clone()),
        )
        .child(filter_row);

    let q = props.search_query.trim().to_ascii_lowercase();
    let cat = props.selected_category.as_ref();
    let filtered: Vec<&ModelEntryProps> = props
        .models
        .iter()
        .filter(|m| {
            let cat_ok = cat == "all" || m.category.as_ref().eq_ignore_ascii_case(cat);
            let q_ok = q.is_empty()
                || m.name.to_ascii_lowercase().contains(&q)
                || m.relative_path.to_ascii_lowercase().contains(&q)
                || m.category.to_ascii_lowercase().contains(&q);
            cat_ok && q_ok
        })
        .collect();

    if filtered.is_empty() {
        card = card.child(
            Text::new(
                "No model weights matched. Drop `.safetensors`, `.onnx`, `.gguf`, or `.rten` files into `models/<category>/` or add an external folder below.",
            )
            .sm()
            .muted()
            .theme(theme.clone()),
        );
    } else {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for (idx, model) in filtered.iter().enumerate() {
            let mut row = Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    Text::new(model.name.clone())
                                        .sm()
                                        .medium()
                                        .primary()
                                        .theme(theme.clone()),
                                )
                                .child(
                                    Badge::new(model.category_label.clone())
                                        .filled(true)
                                        .theme(theme.clone())
                                        .density(density),
                                )
                                .child(
                                    Badge::new(if model.from_extra_path {
                                        "Shared"
                                    } else {
                                        "Local"
                                    })
                                    .color(if model.from_extra_path {
                                        theme.status.info
                                    } else {
                                        theme.status.success
                                    })
                                    .filled(true)
                                    .theme(theme.clone())
                                    .density(density),
                                ),
                        )
                        .child(
                            Text::new(format!(
                                "{} · .{}",
                                model.relative_path, model.extension
                            ))
                            .sm()
                            .mono()
                            .muted()
                            .theme(theme.clone()),
                        ),
                );

            let mut actions = Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(model.size_label.clone())
                        .sm()
                        .mono()
                        .secondary()
                        .theme(theme.clone()),
                );

            if !model.from_extra_path {
                let mut del_btn = Button::icon_square("trash")
                    .id(SharedString::from(format!("mp-model-del-{idx}")))
                    .size(ButtonSize::Small)
                    .ghost()
                    .tooltip("Delete local model file")
                    .theme(theme.clone())
                    .density(density);
                if let Some(cb) = on_event {
                    let f = cb.clone();
                    let id = model.id.clone();
                    del_btn = del_btn.on_click(move |w, cx| {
                        f(ModelsPluginsEvent::DeleteLocalModel(id.clone()), w, cx);
                    });
                }
                actions = actions.child(del_btn);
            }

            row = row.child(actions);
            card = card.child(row);
        }
    }

    card
}

fn render_extra_paths_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let cat_items: Vec<DropdownItem> = EXTRA_PATH_CATEGORIES
        .iter()
        .map(|(id, label)| DropdownItem::Option(DropdownOption::new(*id, *label)))
        .collect();
    let mut cat_dd = Dropdown::from_items(
        "mp-extra-cat",
        cat_items,
        Some(props.extra_path_category.clone()),
    )
    .width(px(140.0))
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        cat_dd = cat_dd.on_select(move |cat, w, cx| {
            f(ModelsPluginsEvent::ExtraPathCategoryChanged(cat), w, cx);
        });
    }

    let mut path_input = TextInput::new("mp-extra-path-input", props.extra_path_draft.clone())
        .mono(true)
        .placeholder("e.g. D:\\ComfyUI\\models\\checkpoints")
        .clearable(true)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f1 = cb.clone();
        let f2 = cb.clone();
        path_input = path_input
            .on_change(move |v, w, cx| f1(ModelsPluginsEvent::ExtraPathDraftChanged(v), w, cx))
            .on_submit(move |_, w, cx| f2(ModelsPluginsEvent::AddExtraPath, w, cx));
    }

    let mut browse_btn = Button::icon_square("folder-open")
        .id("mp-extra-browse")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Browse folder…")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        browse_btn =
            browse_btn.on_click(move |w, cx| f(ModelsPluginsEvent::BrowseExtraPath, w, cx));
    }

    let mut add_btn = Button::new("Add")
        .id("mp-extra-add")
        .icon("plus")
        .size(ButtonSize::Medium)
        .disabled(props.extra_path_draft.trim().is_empty())
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        add_btn = add_btn.on_click(move |w, cx| f(ModelsPluginsEvent::AddExtraPath, w, cx));
    }

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Shared / Extra Model Folders (ComfyUI-Compatible)")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new(
                "Mount existing model directories read-only without copying gigabytes of weights.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        )
        .child(
            Row::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(cat_dd)
                .child(div().flex_1().min_w_0().child(path_input))
                .child(browse_btn)
                .child(add_btn),
        );

    if !props.extra_paths.is_empty() {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for (idx, item) in props.extra_paths.iter().enumerate() {
            let mut rm_btn = Button::icon_square("x")
                .id(SharedString::from(format!("mp-extra-rm-{idx}")))
                .size(ButtonSize::Small)
                .ghost()
                .tooltip("Remove extra model folder")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = on_event {
                let f = cb.clone();
                let category = item.category.clone();
                let path = item.path.clone();
                rm_btn = rm_btn.on_click(move |w, cx| {
                    f(
                        ModelsPluginsEvent::RemoveExtraPath {
                            category: category.clone(),
                            path: path.clone(),
                        },
                        w,
                        cx,
                    );
                });
            }
            card = card.child(
                Row::new()
                    .fill()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Row::new()
                            .gap_small()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                Badge::new(item.category_label.clone())
                                    .filled(true)
                                    .theme(theme.clone())
                                    .density(density),
                            )
                            .child(
                                Text::new(item.path.clone())
                                    .sm()
                                    .mono()
                                    .primary()
                                    .theme(theme.clone()),
                            ),
                    )
                    .child(rm_btn),
            );
        }
    }

    card
}

// ── Section 2: Blender-Style Python Add-ons ──────────────────────────────────

fn render_python_env_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let mut check_btn = Button::new(if props.busy { "Checking…" } else { "Check Python" })
        .id("mp-py-check")
        .icon("player-play")
        .size(ButtonSize::Medium)
        .disabled(props.busy)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        check_btn = check_btn.on_click(move |w, cx| f(ModelsPluginsEvent::CheckPython, w, cx));
    }

    let mut py_input = TextInput::new("mp-py-path", props.python_path.clone())
        .mono(true)
        .placeholder("Auto-detect system python / venv (e.g. .venv/Scripts/python.exe)")
        .clearable(true)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        py_input =
            py_input.on_change(move |v, w, cx| f(ModelsPluginsEvent::PythonPathChanged(v), w, cx));
    }

    let mut browse_btn = Button::icon_square("folder-open")
        .id("mp-py-browse")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Select Python executable…")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        browse_btn =
            browse_btn.on_click(move |w, cx| f(ModelsPluginsEvent::BrowsePythonPath, w, cx));
    }

    let mut lru_input = NumberInput::new(
        "mp-py-max-models",
        props.max_loaded_models as f32,
        1.0..=16.0,
    )
    .step(1.0)
    .integer()
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        lru_input = lru_input.on_change(move |v, w, cx| {
            f(
                ModelsPluginsEvent::SetMaxLoadedModels(v.round().clamp(1.0, 16.0) as u32),
                w,
                cx,
            );
        });
    }

    Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Python Sidecar Runtime")
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(check_btn),
        )
        .child(
            Row::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(div().flex_1().min_w_0().child(py_input))
                .child(browse_btn),
        )
        .child(
            Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Warm Models in VRAM (LRU Limit)")
                        .sm()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(lru_input),
        )
}

fn render_builtin_addons_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let builtin_addons: Vec<&InstalledAddonProps> =
        props.addons.iter().filter(|a| a.is_builtin).collect();

    let mut open_btn = Button::icon_square("folder-open")
        .id("mp-builtin-open-dir")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Open built-in-plugins folder")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        open_btn =
            open_btn.on_click(move |w, cx| f(ModelsPluginsEvent::OpenBuiltinPluginsFolder, w, cx));
    }

    let mut check_btn = Button::icon_square("refresh")
        .id("mp-builtin-check")
        .size(ButtonSize::Medium)
        .ghost()
        .disabled(props.builtin_checking || props.builtin_updating)
        .tooltip("Check built-in plugin updates")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        check_btn =
            check_btn.on_click(move |w, cx| f(ModelsPluginsEvent::CheckBuiltinUpdates, w, cx));
    }

    let mut update_btn = Button::new(if props.builtin_updating {
        "Updating…"
    } else {
        "Update Built-in"
    })
    .id("mp-builtin-update")
    .icon("cloud-download")
    .size(ButtonSize::Medium)
    .disabled(props.builtin_updating)
    .theme(theme.clone())
    .density(density);
    if props.builtin_update_available {
        update_btn = update_btn.primary();
    }
    if let Some(cb) = on_event {
        let f = cb.clone();
        update_btn =
            update_btn.on_click(move |w, cx| f(ModelsPluginsEvent::UpdateBuiltinAddons, w, cx));
    }

    let mut title_row = Row::new()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Built-in Add-ons")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Badge::new(format!("{}", builtin_addons.len()))
                .mono()
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    if props.builtin_update_available {
        title_row = title_row.child(
            Badge::new("Update available")
                .color(theme.accent)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    } else if !props.builtin_sync_label.trim().is_empty() {
        title_row = title_row.child(
            Badge::new(props.builtin_sync_label.clone())
                .mono()
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }

    let header = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(title_row)
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(open_btn)
                .child(check_btn)
                .child(update_btn),
        );

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(
            Text::new(
                "Official add-ons synced from the repository's `built-in-plugins/` folder. Click Update Built-in to download the latest versions without touching your external add-ons.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        );

    if !props.builtin_status_detail.trim().is_empty() {
        card = card.child(
            Text::new(props.builtin_status_detail.clone())
                .sm()
                .muted()
                .theme(theme.clone()),
        );
    }

    if builtin_addons.is_empty() {
        card = card.child(
            Text::new(format!(
                "No built-in add-ons synced yet in `{}`. Click Update Built-in to download them.",
                props.builtin_plugins_dir
            ))
            .sm()
            .muted()
            .theme(theme.clone()),
        );
    } else {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for (idx, addon) in builtin_addons.iter().enumerate() {
            card = card.child(render_addon_row(
                "mp-builtin",
                idx,
                addon,
                false,
                on_event,
                theme,
                density,
            ));
        }
    }

    card
}

fn render_external_addons_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let external_addons: Vec<&InstalledAddonProps> =
        props.addons.iter().filter(|a| !a.is_builtin).collect();

    let mut install_btn = Button::new("Install from Disk…")
        .id("mp-addon-install")
        .icon("download")
        .primary()
        .size(ButtonSize::Medium)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        install_btn =
            install_btn.on_click(move |w, cx| f(ModelsPluginsEvent::InstallAddonFromDisk, w, cx));
    }

    let mut open_btn = Button::icon_square("folder-open")
        .id("mp-external-open-dir")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Open external-plugins folder")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        open_btn = open_btn
            .on_click(move |w, cx| f(ModelsPluginsEvent::OpenExternalPluginsFolder, w, cx));
    }

    let mut reload_btn = Button::icon_square("refresh")
        .id("mp-addon-reload")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Reload all add-ons")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        reload_btn = reload_btn.on_click(move |w, cx| f(ModelsPluginsEvent::ReloadAddons, w, cx));
    }

    let header = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("External Add-ons")
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("{}", external_addons.len()))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(open_btn)
                .child(reload_btn)
                .child(install_btn),
        );

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(header)
        .child(
            Text::new(
                "User-installed Python add-ons: install any single `.py` file or `.zip` package with `duckx_info` and `main(addon)`. Enabled `duckx.Node` classes appear directly in Shift+A.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        );

    if external_addons.is_empty() {
        card = card.child(
            Text::new(format!(
                "No external add-ons installed yet in `{}`.",
                props.external_plugins_dir
            ))
            .sm()
            .muted()
            .theme(theme.clone()),
        );
    } else {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for (idx, addon) in external_addons.iter().enumerate() {
            card = card.child(render_addon_row(
                "mp-external",
                idx,
                addon,
                true,
                on_event,
                theme,
                density,
            ));
        }
    }

    card
}

fn render_addon_row(
    id_prefix: &str,
    idx: usize,
    addon: &InstalledAddonProps,
    allow_remove: bool,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let mut toggle = Switch::new(
        SharedString::from(format!("{id_prefix}-sw-{idx}")),
        addon.enabled,
    )
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        let id = addon.id.clone();
        toggle = toggle.on_toggle(move |enabled, w, cx| {
            f(
                ModelsPluginsEvent::ToggleAddon {
                    id: id.clone(),
                    enabled,
                },
                w,
                cx,
            );
        });
    }

    let mut title_row = Row::new()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new(addon.name.clone())
                .sm()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Badge::new(format!("v{}", addon.version))
                .mono()
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(addon.category.clone())
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(if addon.is_single_file {
                ".py"
            } else {
                "Package"
            })
            .mono()
            .filled(true)
            .theme(theme.clone())
            .density(density),
        );
    if addon.is_builtin {
        title_row = title_row.child(
            Badge::new("Built-in")
                .color(theme.accent)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }

    let mut meta_col = Column::new()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(title_row);

    if !addon.description.trim().is_empty() {
        meta_col = meta_col.child(
            Text::new(addon.description.clone())
                .sm()
                .secondary()
                .theme(theme.clone()),
        );
    }

    let mut detail_parts = Vec::new();
    if !addon.author.trim().is_empty() {
        detail_parts.push(format!("by {}", addon.author));
    }
    if !addon.node_names.is_empty() {
        detail_parts.push(format!(
            "Nodes ({}): {}",
            addon.node_names.len(),
            addon
                .node_names
                .iter()
                .map(|s| s.as_ref())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !addon.tools.is_empty() {
        detail_parts.push(format!(
            "Tools: {}",
            addon
                .tools
                .iter()
                .map(|s| s.as_ref())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !detail_parts.is_empty() {
        meta_col = meta_col.child(
            Text::new(detail_parts.join(" · "))
                .sm()
                .muted()
                .theme(theme.clone()),
        );
    }

    let mut row = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(toggle)
                .child(div().flex_1().min_w_0().child(meta_col)),
        );

    if allow_remove {
        let mut rm_btn = Button::icon_square("trash")
            .id(SharedString::from(format!("{id_prefix}-rm-{idx}")))
            .size(ButtonSize::Small)
            .ghost()
            .tooltip("Uninstall add-on")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            let id = addon.id.clone();
            rm_btn =
                rm_btn.on_click(move |w, cx| f(ModelsPluginsEvent::RemoveAddon(id.clone()), w, cx));
        }
        row = row.child(rm_btn);
    }

    row
}

// ── Section 3: Central Tool Routing & Workflow Presets ───────────────────────

fn render_tool_routing_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Default Tool Backends")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new(
                "Assign a native Rust engine, AI provider, local model file, or Workflow Preset to each canvas tool.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        );

    for binding in &props.tool_bindings {
        let items = build_tool_dropdown_items(&binding.options);
        let mut dd = Dropdown::from_items(
            SharedString::from(format!("mp-tool-dd-{}", binding.tool_id)),
            items,
            Some(binding.selected_value.clone()),
        )
        .width(px(260.0))
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            let tid = binding.tool_id.clone();
            dd = dd.on_select(move |val, w, cx| {
                f(
                    ModelsPluginsEvent::SetToolBinding {
                        tool_id: tid.clone(),
                        value: val,
                    },
                    w,
                    cx,
                );
            });
        }

        card = card.child(
            Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new(binding.label.clone())
                                .sm()
                                .medium()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Text::new(binding.description.clone())
                                .sm()
                                .muted()
                                .theme(theme.clone()),
                        ),
                )
                .child(dd),
        );
    }

    card
}

fn render_presets_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let mut name_input = TextInput::new("mp-preset-name", props.preset_name_draft.clone())
        .placeholder(if props.selected_canvas_nodes > 0 {
            "Preset name (e.g. Upscale 2x + Sharpen)"
        } else {
            "Select nodes on canvas to save as preset…"
        })
        .clearable(true)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f1 = cb.clone();
        let f2 = cb.clone();
        name_input = name_input
            .on_change(move |v, w, cx| f1(ModelsPluginsEvent::PresetNameDraftChanged(v), w, cx))
            .on_submit(move |_, w, cx| f2(ModelsPluginsEvent::SaveSelectedNodesAsPreset, w, cx));
    }

    let tool_items: Vec<DropdownItem> = PRESET_TOOL_OPTIONS
        .iter()
        .map(|(id, label)| DropdownItem::Option(DropdownOption::new(*id, *label)))
        .collect();
    let mut tool_dd = Dropdown::from_items(
        "mp-preset-tool",
        tool_items,
        Some(props.preset_tool_draft.clone()),
    )
    .width(px(165.0))
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        tool_dd = tool_dd.on_select(move |val, w, cx| {
            f(ModelsPluginsEvent::PresetToolDraftChanged(val), w, cx);
        });
    }

    let can_save = props.selected_canvas_nodes > 0 && !props.preset_name_draft.trim().is_empty();
    let mut save_btn = Button::new(if props.selected_canvas_nodes > 0 {
        format!("Save ({})", props.selected_canvas_nodes)
    } else {
        "Save Selected".into()
    })
    .id("mp-preset-save")
    .icon("plus")
    .primary()
    .size(ButtonSize::Medium)
    .disabled(!can_save)
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        save_btn =
            save_btn.on_click(move |w, cx| f(ModelsPluginsEvent::SaveSelectedNodesAsPreset, w, cx));
    }

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Workflow Tool Presets")
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("{}", props.presets.len()))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(
            Text::new(
                "Capture any selected Rust + Python AI node graph as a reusable preset. Saved presets also appear in Shift+A.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        )
        .child(
            Row::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(div().flex_1().min_w_0().child(name_input))
                .child(tool_dd)
                .child(save_btn),
        );

    if props.presets.is_empty() {
        card = card.child(
            Text::new("No workflow presets saved yet. Select one or more nodes on the canvas, enter a name above, and click Save.")
                .sm()
                .muted()
                .theme(theme.clone()),
        );
    } else {
        card = card.child(Divider::horizontal().theme(theme.clone()));
        for (idx, preset) in props.presets.iter().enumerate() {
            let mut insert_btn = Button::new("Insert")
                .id(SharedString::from(format!("mp-preset-insert-{idx}")))
                .icon("plus")
                .size(ButtonSize::Small)
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = on_event {
                let f = cb.clone();
                let id = preset.id.clone();
                insert_btn = insert_btn.on_click(move |w, cx| {
                    f(ModelsPluginsEvent::InsertPresetOnCanvas(id.clone()), w, cx);
                });
            }

            let mut del_btn = Button::icon_square("trash")
                .id(SharedString::from(format!("mp-preset-del-{idx}")))
                .size(ButtonSize::Small)
                .ghost()
                .tooltip("Delete workflow preset")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = on_event {
                let f = cb.clone();
                let id = preset.id.clone();
                del_btn = del_btn
                    .on_click(move |w, cx| f(ModelsPluginsEvent::DeletePreset(id.clone()), w, cx));
            }

            let mut title_row = Row::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(preset.name.clone())
                        .sm()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("{} nodes", preset.node_count))
                        .mono()
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                );
            if let Some(ref tool) = preset.tool_id {
                title_row = title_row.child(
                    Badge::new(tool.clone())
                        .color(theme.accent)
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let mut meta = Column::new()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(title_row);
            if !preset.description.trim().is_empty() {
                meta = meta.child(
                    Text::new(preset.description.clone())
                        .sm()
                        .muted()
                        .theme(theme.clone()),
                );
            }

            card = card.child(
                Row::new()
                    .fill()
                    .justify_between()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(div().flex_1().min_w_0().child(meta))
                    .child(
                        Row::new()
                            .gap_small()
                            .theme(theme.clone())
                            .density(density)
                            .child(insert_btn)
                            .child(del_btn),
                    ),
            );
        }
    }

    card
}
