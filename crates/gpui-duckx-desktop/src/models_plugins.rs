//! Core-agnostic Settings → Models & Add-ons panel (`DESIGN.md` §9.2).
//!
//! Covers local AI weights & VRAM cache controls, Blender-style Python Add-ons
//! (`.py` / `.zip` / folder install, enable/disable switches, Python runtime
//! config), default tool backend routing, and reusable Node Graph Workflow
//! Presets — using strictly `Theme`/`Density` tokens, Tabler icons, and the
//! Nested Curves Frame System (`Frame::medium()` cards inside `Modal`'s
//! `Frame::large()`).

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, IntoElement, ParentElement, SharedString, Styled, Window, div, px};
use gpui_duckx_primitives::{
    Badge, Button, ButtonSize, Column, Divider, Dropdown, DropdownItem, DropdownOption, Frame,
    Row, SegmentedControl, SegmentedOption, SurfaceKind, Switch, Text, TextInput, resolve_theme,
};
use gpui_duckx_theme::{Density, Theme};

#[path = "models_plugins_runtime.rs"]
mod runtime_ui;
use runtime_ui::render_python_env_card;

/// Compact health state for one installed Python add-on row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddonHealthUi {
    Ready,
    NeedsSetup,
    UpdateAvailable,
    Error,
    #[default]
    Unknown,
}

/// Compact health state for one Python package dependency row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PackageHealthUi {
    Installed,
    UpdateAvailable,
    NeedsUpgrade,
    Missing,
    #[default]
    Unknown,
}

/// One Python dependency row displayed under Settings → Add-ons → Runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePackageProps {
    pub name: SharedString,
    pub spec: SharedString,
    pub installed_version: Option<SharedString>,
    pub latest_version: Option<SharedString>,
    pub status: PackageHealthUi,
    pub required_by: SharedString,
}

/// Sub-section inside Settings → AI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelsPluginsSection {
    #[default]
    Providers,
    Models,
    ToolsPresets,
}

impl ModelsPluginsSection {
    pub const ALL: [Self; 3] = [Self::Providers, Self::Models, Self::ToolsPresets];

    pub fn id(self) -> &'static str {
        match self {
            Self::Providers => "providers",
            Self::Models => "models",
            Self::ToolsPresets => "tools-presets",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Providers => "Providers",
            Self::Models => "Models & VRAM",
            Self::ToolsPresets => "Tools & Presets",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "models" => Self::Models,
            "tools-presets" => Self::ToolsPresets,
            _ => Self::Providers,
        }
    }
}

/// Sub-section inside Settings → Add-ons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddonsSection {
    #[default]
    Builtin,
    External,
    Runtime,
}

impl AddonsSection {
    pub const ALL: [Self; 3] = [Self::Builtin, Self::External, Self::Runtime];

    pub fn id(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::External => "external",
            Self::Runtime => "runtime",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Builtin => "Built-in",
            Self::External => "External",
            Self::Runtime => "Runtime",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "external" => Self::External,
            "runtime" => Self::Runtime,
            _ => Self::Builtin,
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

/// One configured shared/extra model directory row.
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
    pub health_status: AddonHealthUi,
    pub health_label: SharedString,
    pub health_detail: SharedString,
    pub can_install_deps: bool,
    pub needs_model_files: bool,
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
    pub active_addons_section: AddonsSection,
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

    // Runtime setup & dependency health
    pub runtime_probed: bool,
    pub runtime_checking: bool,
    pub runtime_busy: bool,
    pub runtime_task_label: SharedString,
    pub runtime_python_found: bool,
    pub runtime_python_summary: SharedString,
    pub runtime_is_managed_venv: bool,
    pub runtime_managed_venv_exists: bool,
    pub runtime_error: SharedString,
    pub runtime_backend: SharedString,
    pub runtime_cpu_torch_on_gpu: bool,
    pub runtime_packages: Vec<RuntimePackageProps>,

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
            active_section: ModelsPluginsSection::Providers,
            active_addons_section: AddonsSection::Builtin,
            busy: false,
            models_root_dir: SharedString::default(),
            total_disk_label: "0 B".into(),
            selected_category: "all".into(),
            search_query: SharedString::default(),
            models: Vec::new(),
            extra_paths: Vec::new(),
            extra_path_category: "all".into(),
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
            runtime_probed: false,
            runtime_checking: false,
            runtime_busy: false,
            runtime_task_label: SharedString::default(),
            runtime_python_found: false,
            runtime_python_summary: SharedString::default(),
            runtime_is_managed_venv: false,
            runtime_managed_venv_exists: false,
            runtime_error: SharedString::default(),
            runtime_backend: "auto".into(),
            runtime_cpu_torch_on_gpu: false,
            runtime_packages: Vec::new(),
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
    SelectAddonsSection(AddonsSection),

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

    // Runtime setup & dependency installer
    RuntimeBackendChanged(SharedString),
    SetupManagedVenv,
    UseManagedVenv,
    ReinstallTorchBackend,
    CheckPackageUpdates,
    InstallAllMissingDeps,
    UpdateOutdatedPackages,
    InstallAddonDeps(SharedString),
    InstallSinglePackage {
        spec: SharedString,
        upgrade: bool,
    },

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

pub(super) fn density_width(desktop_px: f32, density: Density) -> gpui::Pixels {
    match density {
        Density::Desktop => px(desktop_px),
        Density::Touch => px(desktop_px * 1.2),
    }
}

struct AddonRenderCtx<'a> {
    allow_remove: bool,
    runtime_busy: bool,
    on_event: &'a Option<ModelsPluginsEventCallback>,
    theme: &'a Theme,
    density: Density,
}

const CATEGORY_FILTER_OPTIONS: &[(&str, &str)] = &[
    ("all", "All Categories"),
    ("ocr", "OCR"),
    ("checkpoints", "Checkpoints"),
    ("diffusion_models", "Diffusion Models"),
    ("vae", "VAE"),
    ("loras", "LoRAs"),
    ("upscale", "Upscale"),
    ("vlm", "Vision / VLM"),
    ("embeddings", "Embeddings"),
    ("custom", "Custom"),
];

const EXTRA_PATH_CATEGORIES: &[(&str, &str)] = &[
    ("all", "All Categories"),
    ("checkpoints", "Checkpoints"),
    ("diffusion_models", "Diffusion Models"),
    ("vae", "VAE"),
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

/// Settings → AI body panel for Models & VRAM and Tools & Presets.
#[derive(IntoElement)]
pub struct ModelsPluginsPanel {
    props: ModelsPluginsProps,
    show_section_tabs: bool,
    on_event: Option<ModelsPluginsEventCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ModelsPluginsPanel {
    pub fn new(props: ModelsPluginsProps) -> Self {
        Self {
            props,
            show_section_tabs: true,
            on_event: None,
            theme: None,
            density: None,
        }
    }

    /// Toggles the internal sub-section `SegmentedControl` (set to `false` when
    /// embedded under a parent tab switcher such as `SettingsTab::Ai`).
    pub fn show_section_tabs(mut self, show: bool) -> Self {
        self.show_section_tabs = show;
        self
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

/// Standalone Settings → Add-ons body panel (Python runtime + built-in/external add-ons).
#[derive(IntoElement)]
pub struct AddonsPanel {
    props: ModelsPluginsProps,
    on_event: Option<ModelsPluginsEventCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl AddonsPanel {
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

impl RenderOnce for AddonsPanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let props = self.props;
        let on_event = self.on_event;

        let selected_idx = AddonsSection::ALL
            .iter()
            .position(|&s| s == props.active_addons_section)
            .unwrap_or(0);
        let mut section_control = SegmentedControl::new(
            "addons-section-tabs",
            AddonsSection::ALL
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
                let sec = AddonsSection::ALL
                    .get(idx)
                    .copied()
                    .unwrap_or(AddonsSection::Builtin);
                f(ModelsPluginsEvent::SelectAddonsSection(sec), w, cx);
            });
        }

        let mut root = Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .density(density)
            .child(section_control);

        match props.active_addons_section {
            AddonsSection::Builtin => {
                root = root.child(render_builtin_addons_card(
                    &props, &on_event, &theme, density,
                ));
            }
            AddonsSection::External => {
                root = root.child(render_external_addons_card(
                    &props, &on_event, &theme, density,
                ));
            }
            AddonsSection::Runtime => {
                root = root.child(render_python_env_card(&props, &on_event, &theme, density));
            }
        }

        root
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

        let mut root = Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .density(density);

        // ── Sub-section selector (when used standalone) ───────────────────────
        if self.show_section_tabs {
            let sections = [
                ModelsPluginsSection::Models,
                ModelsPluginsSection::ToolsPresets,
            ];
            let selected_idx = sections
                .iter()
                .position(|&s| s == props.active_section)
                .unwrap_or(0);
            let mut section_control = SegmentedControl::new(
                "mp-section-tabs",
                sections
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
                    let sec = sections
                        .get(idx)
                        .copied()
                        .unwrap_or(ModelsPluginsSection::Models);
                    f(ModelsPluginsEvent::SelectSection(sec), w, cx);
                });
            }
            root = root.child(section_control);
        }

        match props.active_section {
            ModelsPluginsSection::Models | ModelsPluginsSection::Providers => {
                root = root
                    .child(render_vram_card(&props, &on_event, &theme, density))
                    .child(render_local_models_card(&props, &on_event, &theme, density))
                    .child(render_extra_paths_card(&props, &on_event, &theme, density));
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
        .wrap()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .wrap()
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
                        div().flex_1().min_w_0().child(
                            Text::new(item.key.clone())
                                .sm()
                                .mono()
                                .primary()
                                .theme(theme.clone()),
                        ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Badge::new(item.backend.clone())
                                .mono()
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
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
        .wrap()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .wrap()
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
    .width(density_width(170.0, density))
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
        .wrap()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(category_dd)
        .child(div().flex_1().min_w(px(150.0)).child(search_input));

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
                    div().flex_1().min_w_0().child(
                        Column::new()
                            .gap_small()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                Row::new()
                                    .wrap()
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

            row = row.child(div().flex_shrink_0().child(actions));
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
    .width(density_width(140.0, density))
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
        .placeholder("e.g. D:\\AI Models or D:\\models\\checkpoints")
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
            Text::new("Shared / Extra Model Folders")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new(
                "Mount existing local model directories read-only without copying gigabytes of weights.",
            )
            .sm()
            .secondary()
            .theme(theme.clone()),
        )
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(cat_dd)
                .child(div().flex_1().min_w(px(150.0)).child(path_input))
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
                        div().flex_1().min_w_0().child(
                            Row::new()
                                .wrap()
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
                        ),
                    )
                    .child(div().flex_shrink_0().child(rm_btn)),
            );
        }
    }

    card
}

// ── Section 2: Blender-Style Python Add-ons ──────────────────────────────────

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
        .tooltip("Refresh add-ons & check built-in updates")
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
        .wrap()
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
        .wrap()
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
        card = append_grouped_addons(
            card,
            "mp-builtin",
            &builtin_addons,
            &AddonRenderCtx {
                allow_remove: false,
                runtime_busy: props.runtime_busy,
                on_event,
                theme,
                density,
            },
        );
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
        .wrap()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .wrap()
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
        card = append_grouped_addons(
            card,
            "mp-external",
            &external_addons,
            &AddonRenderCtx {
                allow_remove: true,
                runtime_busy: props.runtime_busy,
                on_event,
                theme,
                density,
            },
        );
    }

    card
}

fn group_addons_by_category<'a>(
    addons: &[&'a InstalledAddonProps],
) -> Vec<(SharedString, Vec<&'a InstalledAddonProps>)> {
    let mut groups: BTreeMap<String, (SharedString, Vec<&'a InstalledAddonProps>)> =
        BTreeMap::new();
    for &addon in addons {
        let trimmed = addon.category.trim();
        let display: SharedString = if trimmed.is_empty() {
            "General".into()
        } else {
            trimmed.to_string().into()
        };
        let key = display.to_ascii_lowercase();
        groups
            .entry(key)
            .or_insert_with(|| (display, Vec::new()))
            .1
            .push(addon);
    }
    groups
        .into_values()
        .map(|(label, mut items)| {
            items.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.id.as_ref().cmp(b.id.as_ref()))
            });
            (label, items)
        })
        .collect()
}

fn append_grouped_addons(
    mut card: Frame,
    id_prefix: &str,
    addons: &[&InstalledAddonProps],
    ctx: &AddonRenderCtx<'_>,
) -> Frame {
    for (group_idx, (category_label, group_items)) in
        group_addons_by_category(addons).into_iter().enumerate()
    {
        card = card.child(Divider::horizontal().theme(ctx.theme.clone())).child(
            Row::new()
                .fill()
                .justify_between()
                .gap_small()
                .theme(ctx.theme.clone())
                .density(ctx.density)
                .child(
                    Text::new(category_label.to_uppercase())
                        .xs()
                        .semibold()
                        .muted()
                        .theme(ctx.theme.clone()),
                )
                .child(
                    Badge::new(format!("{}", group_items.len()))
                        .mono()
                        .theme(ctx.theme.clone())
                        .density(ctx.density),
                ),
        );
        let group_prefix = format!("{id_prefix}-{group_idx}");
        for (idx, addon) in group_items.into_iter().enumerate() {
            card = card.child(render_addon_row(&group_prefix, idx, addon, ctx));
        }
    }
    card
}

fn render_addon_row(
    id_prefix: &str,
    idx: usize,
    addon: &InstalledAddonProps,
    ctx: &AddonRenderCtx<'_>,
) -> impl IntoElement {
    let allow_remove = ctx.allow_remove;
    let runtime_busy = ctx.runtime_busy;
    let on_event = ctx.on_event;
    let theme = ctx.theme;
    let density = ctx.density;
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
        .wrap()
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
    if !addon.health_label.trim().is_empty() {
        let (badge_color, icon_name) = match addon.health_status {
            AddonHealthUi::Ready => (theme.status.success, "circle-check"),
            AddonHealthUi::NeedsSetup => (theme.status.warning, "alert-circle"),
            AddonHealthUi::UpdateAvailable => (theme.accent, "arrow-up"),
            AddonHealthUi::Error => (theme.status.error, "circle-x"),
            AddonHealthUi::Unknown => (theme.text.muted, "help-circle"),
        };
        title_row = title_row.child(
            Badge::new(addon.health_label.clone())
                .icon(icon_name)
                .color(badge_color)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }
    if addon.needs_model_files {
        title_row = title_row.child(
            Badge::new("Manual models")
                .icon("info-circle")
                .theme(theme.clone())
                .density(density),
        );
    }

    let mut header_row = Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(div().flex_1().min_w_0().child(title_row));

    let mut actions = Row::new()
        .gap_small()
        .theme(theme.clone())
        .density(density);
    let mut has_actions = false;

    if addon.can_install_deps {
        has_actions = true;
        let mut deps_btn = Button::new(if runtime_busy { "Installing…" } else { "Install Deps" })
            .id(SharedString::from(format!("{id_prefix}-deps-{idx}")))
            .icon("download")
            .size(ButtonSize::Small)
            .disabled(runtime_busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            let id = addon.id.clone();
            deps_btn = deps_btn.on_click(move |w, cx| {
                f(ModelsPluginsEvent::InstallAddonDeps(id.clone()), w, cx)
            });
        }
        actions = actions.child(deps_btn);
    }

    if allow_remove {
        has_actions = true;
        let mut rm_btn = Button::icon_square("trash")
            .id(SharedString::from(format!("{id_prefix}-rm-{idx}")))
            .size(ButtonSize::Medium)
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
        actions = actions.child(rm_btn);
    }
    if has_actions {
        header_row = header_row.child(div().flex_shrink_0().child(actions));
    }

    let mut meta_col = Column::new()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(header_row);

    if !addon.description.trim().is_empty() {
        meta_col = meta_col.child(
            Text::new(addon.description.clone())
                .sm()
                .secondary()
                .theme(theme.clone()),
        );
    }
    if addon.health_status != AddonHealthUi::Ready && !addon.health_detail.trim().is_empty() {
        let detail_color = match addon.health_status {
            AddonHealthUi::Error => theme.status.error,
            AddonHealthUi::NeedsSetup => theme.status.warning,
            AddonHealthUi::UpdateAvailable => theme.accent,
            _ => theme.text.muted,
        };
        meta_col = meta_col.child(
            Text::new(addon.health_detail.clone())
                .xs()
                .color(detail_color)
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

    Row::new()
        .fill()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(toggle)
        .child(div().flex_1().min_w_0().child(meta_col))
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
        .width(density_width(240.0, density))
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
                .wrap()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    div().flex_1().min_w(px(160.0)).child(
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
                    ),
                )
                .child(div().flex_shrink_0().child(dd)),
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
    .width(density_width(165.0, density))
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
                .wrap()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(div().flex_1().min_w(px(150.0)).child(name_input))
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
                .wrap()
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
                        div().flex_shrink_0().child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .density(density)
                                .child(insert_btn)
                                .child(del_btn),
                        ),
                    ),
            );
        }
    }

    card
}

#[cfg(test)]
mod tests {
    use super::{AddonsSection, InstalledAddonProps, group_addons_by_category};

    fn sample_addon(id: &str, name: &str, category: &str) -> InstalledAddonProps {
        InstalledAddonProps {
            id: id.to_string().into(),
            name: name.to_string().into(),
            version: "1.0.0".into(),
            category: category.to_string().into(),
            author: "Test".into(),
            description: "".into(),
            enabled: true,
            is_builtin: false,
            is_single_file: false,
            node_names: Vec::new(),
            tools: Vec::new(),
            health_status: super::AddonHealthUi::Unknown,
            health_label: "".into(),
            health_detail: "".into(),
            can_install_deps: false,
            needs_model_files: false,
        }
    }

    #[test]
    fn addons_section_order_labels_and_round_trip() {
        assert_eq!(AddonsSection::default(), AddonsSection::Builtin);
        let labels: Vec<&str> = AddonsSection::ALL.iter().map(|s| s.label()).collect();
        assert_eq!(labels, ["Built-in", "External", "Runtime"]);
        for sec in AddonsSection::ALL {
            assert_eq!(AddonsSection::from_id(sec.id()), sec);
        }
        assert_eq!(AddonsSection::from_id("unknown"), AddonsSection::Builtin);
    }

    #[test]
    fn group_addons_by_category_merges_case_and_defaults_blank() {
        let a = sample_addon("a", "Zeta", "OCR");
        let b = sample_addon("b", "Alpha", "ocr");
        let c = sample_addon("c", "Blank", "   ");
        let d = sample_addon("d", "Beta", "Examples");
        let refs = [&a, &b, &c, &d];

        let grouped = group_addons_by_category(&refs);
        let keys: Vec<&str> = grouped.iter().map(|(k, _)| k.as_ref()).collect();
        assert_eq!(keys, ["Examples", "General", "OCR"]);

        let ocr_names: Vec<&str> = grouped[2].1.iter().map(|x| x.name.as_ref()).collect();
        assert_eq!(ocr_names, ["Alpha", "Zeta"]);
    }
}
