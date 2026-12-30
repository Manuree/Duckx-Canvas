//! UI-only mock state for the interactive `gpui-duckx-story` Storybook.
//!
//! Strictly contains zero `duckx-core` dependencies.

use gpui::{App, FocusHandle, Pixels, Point, SharedString, point, px, size};
use gpui_duckx::{
    AssetsTab, Color, ColorFill, Density, FrameTier, GradientStop, LinearGradient, ModalGeometry,
    MotionPreference, NodeConnectFlow, NodeWireCut, ObjectBarPlacement, ObjectBarProps,
    PopoverPlacement, SelectionHandle, SettingsModalProps, SlideDirection, SocketDirectionUi,
    SocketTypeUi, Theme, ThemeCatalog, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus,
    ThemeEntry, ThemeListItem, is_builtin_gradient, is_builtin_palette_color,
    normalize_palette_color, same_palette_color,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoryCategory {
    Overview,
    Primitives,
    Desktop,
}

impl StoryCategory {
    pub const ALL: [StoryCategory; 3] = [
        StoryCategory::Overview,
        StoryCategory::Primitives,
        StoryCategory::Desktop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StoryCategory::Overview => "OVERVIEW",
            StoryCategory::Primitives => "PRIMITIVES · gpui-duckx-primitives",
            StoryCategory::Desktop => "DESKTOP · gpui-duckx-desktop",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StoryId {
    #[default]
    WidgetGallery,
    // gpui-duckx-primitives
    Frame,
    Layout,
    Text,
    Icon,
    Button,
    ToggleButton,
    SegmentedControl,
    Switch,
    Checkbox,
    Slider,
    NumberInput,
    VectorInput,
    TextInput,
    Dropdown,
    Combobox,
    ColorPicker,
    Popover,
    Submenu,
    Tooltip,
    Badge,
    Snackbar,
    ProgressBar,
    Modal,
    Dialog,
    Motion,
    // gpui-duckx-desktop
    WindowTitleBar,
    ToolDock,
    ObjectBar,
    ContextMenu,
    Selection,
    CanvasWorkspace,
    Nodes,
    ThemeEditor,
    SettingsModal,
    UpdateModal,
    ProcessManager,
    CanvasCards,
    AssetsPanel,
    FindModal,
}

impl StoryId {
    pub const ALL: [StoryId; 40] = [
        StoryId::WidgetGallery,
        // Primitives
        StoryId::Frame,
        StoryId::Layout,
        StoryId::Text,
        StoryId::Icon,
        StoryId::Button,
        StoryId::ToggleButton,
        StoryId::SegmentedControl,
        StoryId::Switch,
        StoryId::Checkbox,
        StoryId::Slider,
        StoryId::NumberInput,
        StoryId::VectorInput,
        StoryId::TextInput,
        StoryId::Dropdown,
        StoryId::Combobox,
        StoryId::ColorPicker,
        StoryId::Popover,
        StoryId::Submenu,
        StoryId::Tooltip,
        StoryId::Badge,
        StoryId::Snackbar,
        StoryId::ProgressBar,
        StoryId::Modal,
        StoryId::Dialog,
        StoryId::Motion,
        // Desktop
        StoryId::WindowTitleBar,
        StoryId::ToolDock,
        StoryId::ObjectBar,
        StoryId::ContextMenu,
        StoryId::Selection,
        StoryId::CanvasWorkspace,
        StoryId::Nodes,
        StoryId::ThemeEditor,
        StoryId::SettingsModal,
        StoryId::AssetsPanel,
        StoryId::FindModal,
        StoryId::UpdateModal,
        StoryId::ProcessManager,
        StoryId::CanvasCards,
    ];

    pub fn category(self) -> StoryCategory {
        match self {
            StoryId::WidgetGallery => StoryCategory::Overview,
            StoryId::Frame
            | StoryId::Layout
            | StoryId::Text
            | StoryId::Icon
            | StoryId::Button
            | StoryId::ToggleButton
            | StoryId::SegmentedControl
            | StoryId::Switch
            | StoryId::Checkbox
            | StoryId::Slider
            | StoryId::NumberInput
            | StoryId::VectorInput
            | StoryId::TextInput
            | StoryId::Dropdown
            | StoryId::Combobox
            | StoryId::ColorPicker
            | StoryId::Popover
            | StoryId::Submenu
            | StoryId::Tooltip
            | StoryId::Badge
            | StoryId::Snackbar
            | StoryId::ProgressBar
            | StoryId::Modal
            | StoryId::Dialog
            | StoryId::Motion => StoryCategory::Primitives,
            StoryId::WindowTitleBar
            | StoryId::ToolDock
            | StoryId::ObjectBar
            | StoryId::ContextMenu
            | StoryId::Selection
            | StoryId::CanvasWorkspace
            | StoryId::Nodes
            | StoryId::ThemeEditor
            | StoryId::SettingsModal
            | StoryId::UpdateModal
            | StoryId::ProcessManager
            | StoryId::CanvasCards
            | StoryId::AssetsPanel
            | StoryId::FindModal => StoryCategory::Desktop,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => "Widget Gallery (All)",
            StoryId::Frame => "Frame / Island",
            StoryId::Layout => "Row / Column / Divider",
            StoryId::Text => "Text",
            StoryId::Icon => "Icon",
            StoryId::Button => "Button",
            StoryId::ToggleButton => "ToggleButton",
            StoryId::SegmentedControl => "SegmentedControl",
            StoryId::Switch => "Switch",
            StoryId::Checkbox => "Checkbox",
            StoryId::Slider => "Slider",
            StoryId::NumberInput => "NumberInput",
            StoryId::VectorInput => "VectorInput",
            StoryId::TextInput => "TextInput",
            StoryId::Dropdown => "Dropdown",
            StoryId::Combobox => "Combobox",
            StoryId::ColorPicker => "ColorPicker",
            StoryId::Popover => "Popover",
            StoryId::Submenu => "Submenu",
            StoryId::Tooltip => "Tooltip",
            StoryId::Badge => "Badge",
            StoryId::Snackbar => "Snackbar",
            StoryId::ProgressBar => "ProgressBar",
            StoryId::Modal => "Modal",
            StoryId::Dialog => "Dialog",
            StoryId::Motion => "Motion",
            StoryId::WindowTitleBar => "WindowTitleBar",
            StoryId::ToolDock => "ToolDock",
            StoryId::ObjectBar => "ObjectBar",
            StoryId::ContextMenu => "ContextMenu",
            StoryId::Selection => "SelectionOverlay",
            StoryId::CanvasWorkspace => "CanvasWorkspace",
            StoryId::Nodes => "NodeCard, SocketPicker & Wire",
            StoryId::ThemeEditor => "ThemeEditor",
            StoryId::SettingsModal => "SettingsModal",
            StoryId::UpdateModal => "UpdateModal",
            StoryId::ProcessManager => "ProcessManager",
            StoryId::CanvasCards => "Canvas Cards",
            StoryId::AssetsPanel => "AssetsPanel",
            StoryId::FindModal => "FindModal",
        }
    }

    pub fn crate_name(self) -> &'static str {
        match self.category() {
            StoryCategory::Overview => "gpui-duckx-story",
            StoryCategory::Primitives => "gpui-duckx-primitives",
            StoryCategory::Desktop => "gpui-duckx-desktop",
        }
    }

    pub fn file_path(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => "crates/gpui-duckx-story/src/stories/widget_gallery.rs",
            StoryId::Frame => "crates/gpui-duckx-primitives/src/panel.rs",
            StoryId::Layout => "crates/gpui-duckx-primitives/src/layout.rs",
            StoryId::Text => "crates/gpui-duckx-primitives/src/text.rs",
            StoryId::Icon => "crates/gpui-duckx-primitives/src/icon.rs",
            StoryId::Button => "crates/gpui-duckx-primitives/src/button.rs",
            StoryId::ToggleButton
            | StoryId::SegmentedControl
            | StoryId::Switch
            | StoryId::Checkbox
            | StoryId::Slider
            | StoryId::NumberInput
            | StoryId::VectorInput
            | StoryId::TextInput => "crates/gpui-duckx-primitives/src/inputs.rs",
            StoryId::Dropdown => "crates/gpui-duckx-primitives/src/dropdown.rs",
            StoryId::Combobox => "crates/gpui-duckx-primitives/src/combobox.rs",
            StoryId::ColorPicker => "crates/gpui-duckx-primitives/src/color_picker.rs",
            StoryId::Popover => "crates/gpui-duckx-primitives/src/popover.rs",
            StoryId::Submenu => "crates/gpui-duckx-primitives/src/submenu.rs",
            StoryId::Tooltip
            | StoryId::Badge
            | StoryId::Snackbar
            | StoryId::ProgressBar
            | StoryId::Modal => "crates/gpui-duckx-primitives/src/feedback.rs",
            StoryId::Dialog => "crates/gpui-duckx-primitives/src/dialog.rs",
            StoryId::Motion => "crates/gpui-duckx-primitives/src/motion.rs",
            StoryId::WindowTitleBar => "crates/gpui-duckx-desktop/src/title_bar.rs",
            StoryId::ToolDock => "crates/gpui-duckx-desktop/src/tool_dock.rs",
            StoryId::ObjectBar => "crates/gpui-duckx-desktop/src/object_bar.rs",
            StoryId::ContextMenu => "crates/gpui-duckx-desktop/src/context_menu.rs",
            StoryId::Selection => "crates/gpui-duckx-desktop/src/selection.rs",
            StoryId::CanvasWorkspace => "crates/gpui-duckx-desktop/src/workspace.rs",
            StoryId::Nodes => "crates/gpui-duckx-desktop/src/nodes.rs",
            StoryId::ThemeEditor => "crates/gpui-duckx-desktop/src/theme_editor.rs",
            StoryId::UpdateModal => "crates/gpui-duckx-desktop/src/update_modal.rs",
            StoryId::ProcessManager => "crates/gpui-duckx-desktop/src/process_manager.rs",
            StoryId::CanvasCards => "crates/gpui-duckx-desktop/src/canvas_*.rs",
            StoryId::SettingsModal | StoryId::AssetsPanel | StoryId::FindModal => {
                "crates/gpui-duckx-desktop/src/modals.rs"
            }
        }
    }

    pub fn short_file(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => "all",
            StoryId::Frame => "panel.rs",
            StoryId::Layout => "layout.rs",
            StoryId::Text => "text.rs",
            StoryId::Icon => "icon.rs",
            StoryId::Button => "button.rs",
            StoryId::ToggleButton
            | StoryId::SegmentedControl
            | StoryId::Switch
            | StoryId::Checkbox
            | StoryId::Slider
            | StoryId::NumberInput
            | StoryId::VectorInput
            | StoryId::TextInput => "inputs.rs",
            StoryId::Dropdown => "dropdown.rs",
            StoryId::Combobox => "combobox.rs",
            StoryId::ColorPicker => "color_picker.rs",
            StoryId::Popover => "popover.rs",
            StoryId::Submenu => "submenu.rs",
            StoryId::Tooltip
            | StoryId::Badge
            | StoryId::Snackbar
            | StoryId::ProgressBar
            | StoryId::Modal => "feedback.rs",
            StoryId::Dialog => "dialog.rs",
            StoryId::Motion => "motion.rs",
            StoryId::WindowTitleBar => "title_bar.rs",
            StoryId::ToolDock => "tool_dock.rs",
            StoryId::ObjectBar => "object_bar.rs",
            StoryId::ContextMenu => "context_menu.rs",
            StoryId::Selection => "selection.rs",
            StoryId::CanvasWorkspace => "workspace.rs",
            StoryId::Nodes => "nodes.rs",
            StoryId::ThemeEditor => "theme_editor.rs",
            StoryId::UpdateModal => "update_modal.rs",
            StoryId::ProcessManager => "process_manager.rs",
            StoryId::CanvasCards => "canvas_*.rs",
            StoryId::SettingsModal | StoryId::AssetsPanel | StoryId::FindModal => "modals.rs",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => "layout-grid",
            StoryId::Frame => "box",
            StoryId::Layout => "columns",
            StoryId::Text => "typography",
            StoryId::Icon => "icons",
            StoryId::Button => "square-rounded",
            StoryId::ToggleButton => "switch-horizontal",
            StoryId::SegmentedControl => "layout-distribute-horizontal",
            StoryId::Switch => "toggle-left",
            StoryId::Checkbox => "checkbox",
            StoryId::Slider => "adjustments-horizontal",
            StoryId::NumberInput => "numbers",
            StoryId::VectorInput => "dimensions",
            StoryId::TextInput => "cursor-text",
            StoryId::Dropdown => "selector",
            StoryId::Combobox => "search",
            StoryId::ColorPicker => "palette",
            StoryId::Popover => "anchor",
            StoryId::Submenu => "circle-square",
            StoryId::Tooltip => "message",
            StoryId::Badge => "tag",
            StoryId::Snackbar => "bell",
            StoryId::ProgressBar => "progress",
            StoryId::Modal => "app-window",
            StoryId::Dialog => "message-question",
            StoryId::Motion => "wave-sine",
            StoryId::WindowTitleBar => "app-window",
            StoryId::ToolDock => "tool",
            StoryId::ObjectBar => "layout-bottombar",
            StoryId::ContextMenu => "menu-2",
            StoryId::Selection => "marquee-2",
            StoryId::CanvasWorkspace => "artboard",
            StoryId::Nodes => "plug-connected",
            StoryId::ThemeEditor => "palette",
            StoryId::SettingsModal => "settings",
            StoryId::UpdateModal => "download",
            StoryId::ProcessManager => "activity",
            StoryId::CanvasCards => "cards",
            StoryId::AssetsPanel => "apps",
            StoryId::FindModal => "search",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => {
                "All UI components in one scrollable egui.rs-style interactive table"
            }
            StoryId::Frame => {
                "Frame tiers (Large / Medium / Small), Nested Curves math, SurfaceKind & Elevation"
            }
            StoryId::Layout => "Row, Column flex helpers and horizontal/vertical hairline Divider",
            StoryId::Text => {
                "Tokenized Text scale (xs–xl), weights, tones, monospace & WCAG contrast"
            }
            StoryId::Icon => {
                "Tabler-only SVG icons in Outline & Filled variants across density sizes"
            }
            StoryId::Button => {
                "5 ButtonLayouts × 3 ButtonSizes (Small / Medium / Large) & 6 interaction states"
            }
            StoryId::ToggleButton => {
                "Binary toggle pill button with optional icon & disabled state"
            }
            StoryId::SegmentedControl => {
                "Horizontal & vertical radio-group control using Medium track + Small items"
            }
            StoryId::Switch => "Binary toggle switch with circular knob & Driven node indicator",
            StoryId::Checkbox => {
                "Binary & indeterminate checkbox using Small frame & contrast-safe check icon"
            }
            StoryId::Slider => {
                "Interactive scrubbable horizontal slider with unit, precision & states"
            }
            StoryId::NumberInput => {
                "Draggable numeric field with optional -/+ steppers, integer/signed modes & inline typing"
            }
            StoryId::VectorInput => {
                "Multi-axis vector input (Vec2, Vec3, Vec4, IVec2) with optional ratio lock & axis accents"
            }
            StoryId::TextInput => {
                "Single-line text input with icon, clear button, focus & clipboard paste"
            }
            StoryId::Dropdown => {
                "Field trigger + floating anchored popover (Large → Medium → Small) with search, groups, icons & keyboard nav"
            }
            StoryId::Combobox => {
                "Editable search field plus filtered list: anchored field mode, or one expanded floating island"
            }
            StoryId::ColorPicker => {
                "Solid & multi-stop LinearGradient fills (per-stop color + opacity), hex input, presets & 27-color palette"
            }
            StoryId::Popover => {
                "Anchored floating Popover with configurable Frame, 12 placements (TopLeft/BottomLeft/TopCenter/BottomCenter…), auto-flip & arbitrary content"
            }
            StoryId::Submenu => {
                "Anchored flyout Submenu built on Popover with selectable actions, icons, shortcuts, sections, scrollable list & empty state"
            }
            StoryId::Tooltip => {
                "Floating tooltip card (Medium Frame default) with title and optional keyboard shortcut badge"
            }
            StoryId::Badge => {
                "Compact status chip / badge (22px desktop) in outlined or filled style"
            }
            StoryId::Snackbar => {
                "Floating toast notification (Success / Warning / Error / Info) + action"
            }
            StoryId::ProgressBar => {
                "Async task progress bar using frame.radius_min (2px) & status tint"
            }
            StoryId::Dialog => {
                "In-app message dialog over a ModalBackdrop: level icon, title, message, role-tagged buttons, Enter / Esc / Tab focus trap"
            }
            StoryId::Modal => {
                "Floating Modal shell (Large Frame, Elevation::Modal) with title-drag move, edge/corner resize, body & footer"
            }
            StoryId::Motion => {
                "Motion tokens (fast/base/slow), easing curves, critically-damped springs, enter surface helper & OS reduced motion"
            }
            StoryId::WindowTitleBar => {
                "Floating-chrome custom window title bar with dirty indicator & custom slots"
            }
            StoryId::ToolDock => {
                "Left vertical floating tool dock (header, scrollable groups, footer)"
            }
            StoryId::ObjectBar => {
                "Context-aware floating property bar with ObjectBarItem / ObjectBarGroup typed builders & driven badges"
            }
            StoryId::ContextMenu => {
                "180px floating right-click menu with sections, shortcuts & flyout submenus"
            }
            StoryId::Selection => {
                "SelectionOverlay (8 scale handles + rotation handle) & SelectionMarquee"
            }
            StoryId::CanvasWorkspace => {
                "Desktop canvas page: title strip with document name and small file buttons, full-height sidebar, stage, zoom button, selection, object-bar slot"
            }
            StoryId::Nodes => {
                "NodeCard + 20 NodeField sub-components, SocketStack, NodeSocketOverlay, SocketPicker, WirePreview & DrivenBadge"
            }
            StoryId::ThemeEditor => {
                "Theme Manager (Built-in vs User), live tokens, opacity/blur/shadow & Global Frame System"
            }
            StoryId::SettingsModal => {
                "Floating & resizable tabbed SettingsModal (General, Appearance, AI, Add-ons, Shortcuts, About)"
            }
            StoryId::UpdateModal => {
                "Release-notes Markdown preview, download/install progress & UpdateModalPhase lifecycle"
            }
            StoryId::ProcessManager => {
                "Bottom-right Floating Island ProcessManager pill & expandable task list"
            }
            StoryId::CanvasCards => {
                "CanvasDocument (Code/Markdown), CanvasTodoList, CanvasScheduledTasks, CanvasCopyFiles, CanvasAsciiArtboard, CanvasComicGrid & CanvasColorPalette"
            }
            StoryId::AssetsPanel => {
                "Right-edge Object Info column with Assets / SVG / PNG / Emoji tabs and the reopen button"
            }
            StoryId::FindModal => {
                "Floating & resizable FindModal (360×132 default) with search input & prev/next steppers"
            }
        }
    }

    pub fn api_signature(self) -> &'static str {
        match self {
            StoryId::WidgetGallery => "stories::widget_gallery::render(app, cx)",
            StoryId::Frame => {
                "Frame::large() | .medium() | .small() | .floating() | .dock() | .modal() | .surface(SurfaceKind)"
            }
            StoryId::Layout => {
                "Row::new().gap_large()/.fill() | Column::new().gap_medium() | Divider::horizontal() | ::vertical()"
            }
            StoryId::Text => {
                "Text::new(s).xs()..xl().medium()/.semibold()/.bold().primary()/.muted().mono()"
            }
            StoryId::Icon => {
                "Icon::new(\"name\").outline() | .filled().size(px) | .fill() | .fill_height() | .fill_width().color(Color)"
            }
            StoryId::Button => {
                "Button::new(l) | ::icon_square(ic) | ::toolbar_icon(ic) | ::list_row(l, t) | ::tab_strip(l) | .large() | .medium() | .small() | .frame_tier(FrameTier) | .padding(px)"
            }
            StoryId::ToggleButton => {
                "ToggleButton::new(id, label, selected).icon(ic).disabled(b).on_toggle(cb)"
            }
            StoryId::SegmentedControl => {
                "SegmentedControl::new(id, options, selected).vertical().disabled(b).on_select(cb)"
            }
            StoryId::Switch => {
                "Switch::new(id, checked).label(l).disabled(b).driven(b).on_toggle(cb)"
            }
            StoryId::Checkbox => {
                "Checkbox::new(id, checked).indeterminate(b).label(l).disabled(b).driven(b).on_toggle(cb)"
            }
            StoryId::Slider => {
                "Slider::new(id, val, min..=max).label(l).unit(u).precision(n).track_gradient(stops).on_change(cb)"
            }
            StoryId::NumberInput => {
                "NumberInput::new(id, val, min..=max).integer().signed(b).fill_width().show_steppers(b).on_change(cb)"
            }
            StoryId::VectorInput => {
                "VectorInput::vec2/vec3/vec4/ivec2(id, vals, range).linkable(b).linked(b).link_between(b).axis_disabled(flags).show_axis_colors(b).axis_colors(c).on_change_vec2(cb)"
            }
            StoryId::TextInput => {
                "TextInput::new(id, val).icon(ic).placeholder(p).clearable(b).focus_handle(h)"
            }
            StoryId::Dropdown => {
                "Dropdown::new(id, options, selected).searchable(b).clearable(b).compact().on_select(cb)"
            }
            StoryId::Combobox => {
                "Combobox::new(id, options, selected).placeholder(p).expanded(b).autofocus(b).on_select(cb)"
            }
            StoryId::ColorPicker => {
                "ColorPicker::new(id, color) | ColorPicker::fill(id, ColorFill).show_hex(b).inline_panel(b).on_fill_change(cb)"
            }
            StoryId::Popover => {
                "Popover::new(id).trigger(el).placement(PopoverPlacement).frame(Frame).open(b).child(content)"
            }
            StoryId::Submenu => {
                "Submenu::new(id, items).trigger(el).open(b).active_id(id).placement(RightTop).on_select(cb)"
            }
            StoryId::Tooltip => {
                "Tooltip::new(title).description(shortcut).placement(Right | Bottom).frame_tier(FrameTier)"
            }
            StoryId::Badge => "Badge::new(label).icon(ic).color(c).filled(b)",
            StoryId::Snackbar => {
                "Snackbar::new(SnackbarKind, msg).action(label, cb).on_dismiss(cb)"
            }
            StoryId::ProgressBar => "ProgressBar::new(0.0..=1.0).label(l).show_percent(b).color(c)",
            StoryId::Dialog => {
                "Dialog::new(id, title).level(l).message(m).button(DialogButton::primary(..)).focus_handle(h).focused(ix).on_choose(cb)"
            }
            StoryId::Modal => {
                "Modal::new(title).icon(ic).floating(geom).draggable(b).resizable(b).on_geometry_change(cb).on_close(cb)"
            }
            StoryId::Motion => {
                "enter_animation(theme, MotionDuration) | SpringPreset::{Snappy,Smooth,Gentle} | with_enter_motion(el, id, theme, tier, SlideDirection) | apply_motion_preference(cx, pref)"
            }
            StoryId::WindowTitleBar => {
                "WindowTitleBar::new(title).subtitle(s).dirty(b).center_slot(el).right_slot(el)"
            }
            StoryId::ToolDock => "ToolDock::standard(active_tool).max_height(h).on_select(cb)",
            StoryId::ObjectBar => {
                "ObjectBar::new(props) | ObjectBar::empty().section([ObjectBarItem::...]).section_with(|g| ...).trailing_item(...)"
            }
            StoryId::ContextMenu => {
                "ContextMenu::sample_object_menu().frame_tier(FrameTier).open_submenu(s).on_select(cb)"
            }
            StoryId::Selection => {
                "SelectionOverlay::new(w, h) | ::from_corners(c) | ::line(a, b) | CanvasHandle::square() | ::circle() | ::anchor(b)"
            }
            StoryId::CanvasWorkspace => {
                "CanvasWorkspace::new(title).zoom(1.0).on_zoom_reset(cb).can_undo(b).on_undo(cb).on_new(cb).on_open(cb).on_save(cb).focus(h) | NewDocumentModal"
            }
            StoryId::Nodes => {
                "NodeCard::new(id, title).child(NodeField::button/int/float/string/bool/dropdown/color/vec2/... ) | SocketPicker | WirePreview"
            }
            StoryId::ThemeEditor => {
                "ThemeEditor::new(ThemeEditorProps).framed(b).body_height(h).on_event(cb)"
            }
            StoryId::SettingsModal => {
                "SettingsModal::new(props).floating(geom).on_geometry_change(cb).on_tab(cb).on_theme_event(cb)"
            }
            StoryId::UpdateModal => {
                "UpdateModal::new(curr, next, notes).phase(UpdateModalPhase).anim(0.0..=1.0).backdrop(b)"
            }
            StoryId::ProcessManager => {
                "ProcessManager::new(items).expanded(b).phase(0.0..=1.0).on_toggle(cb).on_cancel(cb).on_dismiss(cb)"
            }
            StoryId::CanvasCards => {
                "CanvasShape { document, todo, scheduled_tasks, copy_files, ascii_artboard, comic_grid, color_palette, .. }"
            }
            StoryId::AssetsPanel => {
                "AssetsPanel::new(AssetsTab).object_rows(rows).items(entries).on_close(cb) | AssetsReopenButton::new()"
            }
            StoryId::FindModal => {
                "FindModal::new(query, current, total).floating(geom).on_geometry_change(cb).on_prev(cb).on_next(cb)"
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingOverlayKind {
    Generic,
    Settings,
    Find,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceMode {
    #[default]
    Desktop,
    Tablet,
    Phone,
}

impl DeviceMode {
    pub const ALL: [DeviceMode; 3] = [DeviceMode::Desktop, DeviceMode::Tablet, DeviceMode::Phone];

    pub fn label(self) -> &'static str {
        match self {
            DeviceMode::Desktop => "Desktop",
            DeviceMode::Tablet => "Tablet",
            DeviceMode::Phone => "Phone",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            DeviceMode::Desktop => "device-desktop",
            DeviceMode::Tablet => "device-tablet",
            DeviceMode::Phone => "device-mobile",
        }
    }

    pub fn default_density(self) -> Density {
        match self {
            DeviceMode::Desktop => Density::Desktop,
            DeviceMode::Tablet | DeviceMode::Phone => Density::Touch,
        }
    }

    /// Frame dimensions `(width, height)` for simulated mobile/tablet viewports.
    pub fn frame_size(self) -> Option<(f32, f32)> {
        match self {
            DeviceMode::Desktop => None,
            DeviceMode::Tablet => Some((1024.0, 768.0)),
            DeviceMode::Phone => Some((390.0, 844.0)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeDemoWire {
    pub source_obj: usize,
    pub out_key: SharedString,
    pub target_obj: usize,
    pub in_key: SharedString,
    pub ty: SocketTypeUi,
}

#[derive(Clone, Debug)]
pub struct NodeObjDrag {
    pub obj_idx: usize,
    pub start_cursor: Point<Pixels>,
    pub start_origin: Point<Pixels>,
    pub moved: bool,
}

pub struct StoryState {
    pub catalog: ThemeCatalog,
    pub active_theme_id: String,
    pub theme: Theme,
    pub theme_name_draft: String,
    pub theme_is_dirty: bool,
    pub theme_editor_section: ThemeEditorSection,
    pub open_color_token: Option<SharedString>,
    pub theme_status: Option<ThemeEditorStatus>,
    pub device: DeviceMode,
    pub density_override: Option<Density>,
    pub active_story: StoryId,
    pub show_inspector: bool,
    pub inspector_picker_open: bool,

    // Left panel & global Storybook controls
    pub story_filter: String,
    pub story_filter_focus: FocusHandle,
    pub story_disabled: bool,
    pub story_driven: bool,
    pub last_copied: Option<SharedString>,

    // Frame & Icon stories
    pub frame_visible: bool,
    pub frame_bordered: bool,
    pub frame_surface_ix: usize,
    pub frame_elev_ix: usize,
    pub icon_filled: bool,
    pub icon_selected_name: SharedString,

    // Buttons story
    pub btn_clicks: u32,
    pub btn_toggle: bool,
    pub btn_toolbar_ix: usize,
    pub btn_row_ix: usize,
    pub btn_tab_ix: usize,

    // Controls story
    pub ctrl_switch: bool,
    pub ctrl_checkbox: bool,
    pub ctrl_checkbox_indeterminate: bool,
    pub ctrl_toggle: bool,
    pub ctrl_seg_h: usize,
    pub ctrl_seg_v: usize,
    pub ctrl_slider: f32,
    pub ctrl_hue: f32,
    pub ctrl_number: f32,
    pub ctrl_num_show_steppers: bool,
    pub ctrl_num_show_label: bool,
    pub ctrl_num_show_tooltip: bool,
    pub ctrl_vec2: [f32; 2],
    pub ctrl_vec2_linked: bool,
    pub ctrl_vec3: [f32; 3],
    pub ctrl_vec4: [f32; 4],
    pub ctrl_ivec2: [i32; 2],
    pub ctrl_text: String,
    pub ctrl_text_focus: FocusHandle,
    pub ctrl_text_plain: String,
    pub ctrl_text_plain_focus: FocusHandle,
    pub ctrl_dropdown_blend: Option<SharedString>,
    pub ctrl_dropdown_model: Option<SharedString>,
    pub ctrl_dropdown_font: Option<SharedString>,
    pub ctrl_dropdown_zoom: Option<SharedString>,
    pub ctrl_dropdown_controlled_open: bool,
    pub ctrl_combobox: Option<SharedString>,
    pub ctrl_color: Color,
    pub ctrl_picker_open: bool,
    pub ctrl_saved_colors: Vec<Color>,
    pub ctrl_fill: ColorFill,
    pub ctrl_fill_picker_open: bool,
    pub ctrl_trigger_open: Option<SharedString>,
    pub ctrl_saved_gradients: Vec<LinearGradient>,
    pub ctrl_popover_open: bool,
    pub ctrl_popover_placement: PopoverPlacement,
    pub ctrl_popover_tier: FrameTier,
    pub ctrl_popover_radius: f32,
    pub ctrl_popover_toolbar_open: bool,
    pub ctrl_popover_gallery_open: bool,
    pub ctrl_popover_custom_open: Option<SharedString>,
    pub submenu_shapes_open: bool,
    pub submenu_bookmarks_open: bool,
    pub submenu_empty_open: bool,
    pub submenu_variants_open: bool,
    pub submenu_gallery_open: bool,
    pub submenu_selected_shape: SharedString,
    pub submenu_last_action: SharedString,
    pub ctrl_progress: f32,
    pub ctrl_snackbar_visible: bool,
    /// Dialog story: (level, number of buttons) of the live dialog, focused button, last answer.
    pub dialog_demo: Option<(gpui_duckx::DialogLevel, usize)>,
    pub dialog_focused: Option<usize>,
    pub dialog_last_answer: Option<String>,
    pub motion_preference: MotionPreference,
    pub motion_replay_epoch: usize,
    pub motion_spring_toggled: bool,
    pub motion_surface_epoch: usize,
    pub motion_slide_direction: SlideDirection,
    pub motion_presence_open: bool,
    pub modal_demo_count: u32,
    pub modal_demo_open: bool,
    pub modal_demo_draggable: bool,
    pub modal_demo_resizable: bool,
    pub modal_demo_canvas_clicks: u32,
    pub modal_demo_geometry: ModalGeometry,

    // Islands & Node sockets story
    pub titlebar_dirty: bool,
    pub selection_show_rotate: bool,
    pub selection_rotation_deg: f32,
    pub selection_show_radius: bool,
    pub selection_corner_radius: f32,
    pub selection_active_handle: Option<SelectionHandle>,
    pub selection_anchor_selected: [bool; 4],
    pub island_dock_tool: SharedString,
    pub canvas_tool: SharedString,
    pub canvas_next: u32,
    pub canvas_banner: SharedString,
    pub canvas_marks: Vec<(SharedString, f32, f32)>,
    pub canvas_redo: Vec<(SharedString, f32, f32)>,
    pub canvas_selected: Option<SharedString>,
    pub canvas_new_modal_open: bool,
    pub canvas_open_modal_open: bool,
    pub canvas_topbar_recent: bool,
    pub island_object_bar: ObjectBarProps,
    pub objbar_follow_pos: [f32; 2],
    pub objbar_follow_placement: ObjectBarPlacement,
    pub objbar_dash_open: bool,
    pub objbar_stroke_dashed: bool,
    pub objbar_dash_length: f32,
    pub objbar_dash_gap: f32,
    pub canvas_bar_mode: usize,
    pub island_open_submenu: Option<SharedString>,
    pub island_last_action: SharedString,
    pub island_source_socket: SharedString,
    pub island_target_socket: SharedString,
    pub island_wire_dashed: bool,
    pub island_fill_driven: bool,
    pub node_demo_wires: Vec<NodeDemoWire>,
    pub node_demo_flow: NodeConnectFlow<usize>,
    pub node_demo_selected_obj: usize,
    pub node_demo_cut: Option<NodeWireCut>,
    pub node_demo_hovered_wire: Option<usize>,
    pub node_demo_hovered_wire_cursor: Option<Point<Pixels>>,
    pub node_demo_obj_positions: [Point<Pixels>; 3],
    pub node_demo_obj_drag: Option<NodeObjDrag>,
    pub node_demo_active_socket: Option<(usize, SocketDirectionUi, SharedString)>,

    // Example Node showcase state (all 20 NodeField sub-components)
    pub ex_node_clicks: u32,
    pub ex_node_count: i32,
    pub ex_node_scale: f32,
    pub ex_node_opacity: f32,
    pub ex_node_text: String,
    pub ex_node_text_focus: FocusHandle,
    pub ex_node_bool_switch: bool,
    pub ex_node_bool_check: bool,
    pub ex_node_bool_toggle: bool,
    pub ex_node_mode: Option<SharedString>,
    pub ex_node_color: Color,
    pub ex_node_color_open: bool,
    pub ex_node_offset: [f32; 2],
    pub ex_node_offset_linked: bool,
    pub ex_node_xyz: [f32; 3],
    pub ex_node_seg: usize,
    pub ex_node_range: (f32, f32),
    pub ex_node_file_path: String,
    pub ex_node_file_focus: FocusHandle,
    pub ex_node_matrix: Vec<f32>,
    pub ex_node_progress: f32,
    pub ex_node_collapsed: bool,
    pub ex_node_bypassed: bool,
    pub ex_node_driven: bool,
    pub ex_node_sec_extended_collapsed: bool,
    pub ex_node_sec_feedback_collapsed: bool,
    pub ex_node_last_action: SharedString,

    // Modals story
    pub settings_props: SettingsModalProps,
    pub settings_modal_open: bool,
    pub settings_modal_geometry: ModalGeometry,
    pub assets_tab: AssetsTab,
    pub assets_open: bool,
    pub find_query: String,
    pub find_focus: FocusHandle,
    pub dialog_focus: FocusHandle,
    pub find_match_ix: usize,
    pub find_modal_open: bool,
    pub find_modal_geometry: ModalGeometry,
    pub update_modal_phase_ix: usize,
    pub process_expanded: bool,
    pub process_show_completed: bool,

    // Window-level popped-out floating overlay
    pub floating_overlay_kind: Option<FloatingOverlayKind>,
    pub floating_overlay_geometry: ModalGeometry,
}

impl StoryState {
    pub fn default_modal_demo_geometry() -> ModalGeometry {
        ModalGeometry::new(point(px(36.0), px(28.0)), size(px(460.0), px(290.0)))
            .min_size(size(px(300.0), px(220.0)))
    }

    pub fn default_settings_modal_geometry() -> ModalGeometry {
        ModalGeometry::new(point(px(20.0), px(16.0)), size(px(600.0), px(560.0)))
            .min_size(size(px(440.0), px(420.0)))
    }

    pub fn default_find_modal_geometry() -> ModalGeometry {
        ModalGeometry::new(point(px(64.0), px(52.0)), size(px(360.0), px(132.0)))
            .min_size(size(px(320.0), px(124.0)))
    }
    pub fn new(cx: &mut App) -> Self {
        let (catalog, issues) =
            ThemeCatalog::discover_with_issues(ThemeCatalog::default_user_themes_dir());
        let initial = catalog
            .get("builtin:duckx-light")
            .or_else(|| catalog.entries().first())
            .cloned();
        let active_theme_id = initial
            .as_ref()
            .map(|e| e.id.clone())
            .unwrap_or_else(|| "builtin:duckx-light".to_string());
        let theme = initial
            .as_ref()
            .map(|e| e.theme.clone())
            .unwrap_or_else(Theme::duckx_light);
        let theme_name_draft = theme.name.clone();
        let theme_status = if issues.is_empty() {
            None
        } else {
            Some(ThemeEditorStatus::error(format!(
                "Skipped {} invalid theme file(s) in user folder",
                issues.len()
            )))
        };
        let ctrl_color = theme.accent;
        let ctrl_fill = ColorFill::LinearGradient(LinearGradient::new(
            135.0,
            vec![
                GradientStop::new(0.0, Color::hex(0xf7995e).with_alpha(1.0)),
                GradientStop::new(0.55, Color::hex(0xf38ba8).with_alpha(0.80)),
                GradientStop::new(1.0, Color::hex(0x89b4fa).with_alpha(0.12)),
            ],
        ));

        Self {
            catalog,
            active_theme_id,
            theme,
            theme_name_draft,
            theme_is_dirty: false,
            theme_editor_section: ThemeEditorSection::Overview,
            open_color_token: None,
            theme_status,
            device: DeviceMode::Desktop,
            density_override: None,
            active_story: StoryId::WidgetGallery,
            show_inspector: true,
            inspector_picker_open: false,

            story_filter: String::new(),
            story_filter_focus: cx.focus_handle(),
            story_disabled: false,
            story_driven: false,
            last_copied: None,

            frame_visible: true,
            frame_bordered: true,
            frame_surface_ix: 0,
            frame_elev_ix: 1,
            icon_filled: false,
            icon_selected_name: "sparkles".into(),

            btn_clicks: 0,
            btn_toggle: true,
            btn_toolbar_ix: 0,
            btn_row_ix: 0,
            btn_tab_ix: 0,

            ctrl_switch: true,
            ctrl_checkbox: true,
            ctrl_checkbox_indeterminate: false,
            ctrl_toggle: false,
            ctrl_seg_h: 0,
            ctrl_seg_v: 1,
            ctrl_slider: 0.68,
            ctrl_hue: 190.0,
            ctrl_number: 18.0,
            ctrl_num_show_steppers: true,
            ctrl_num_show_label: true,
            ctrl_num_show_tooltip: true,
            ctrl_vec2: [120.0, 80.0],
            ctrl_vec2_linked: true,
            ctrl_vec3: [1.0, 0.5, 0.25],
            ctrl_vec4: [1.0, 0.5, 0.25, 1.0],
            ctrl_ivec2: [16, 24],
            ctrl_text: "Floating Island UI".into(),
            ctrl_text_focus: cx.focus_handle(),
            ctrl_text_plain: String::new(),
            ctrl_text_plain_focus: cx.focus_handle(),
            ctrl_dropdown_blend: Some("multiply".into()),
            ctrl_dropdown_model: Some("claude-sonnet".into()),
            ctrl_dropdown_font: Some("Google Sans".into()),
            ctrl_dropdown_zoom: Some("100".into()),
            ctrl_dropdown_controlled_open: false,
            ctrl_combobox: Some("invert".into()),
            ctrl_color,
            ctrl_picker_open: false,
            ctrl_saved_colors: vec![Color::hex(0x1e293b), Color::hex(0xe11d48)],
            ctrl_fill,
            ctrl_fill_picker_open: false,
            ctrl_trigger_open: None,
            ctrl_saved_gradients: Vec::new(),
            ctrl_popover_open: false,
            ctrl_popover_placement: PopoverPlacement::BottomCenter,
            ctrl_popover_tier: FrameTier::Medium,
            ctrl_popover_radius: 68.0,
            ctrl_popover_toolbar_open: false,
            ctrl_popover_gallery_open: false,
            ctrl_popover_custom_open: None,
            submenu_shapes_open: false,
            submenu_bookmarks_open: false,
            submenu_empty_open: false,
            submenu_variants_open: false,
            submenu_gallery_open: false,
            submenu_selected_shape: "rect".into(),
            submenu_last_action: "Ready".into(),
            ctrl_progress: 0.72,
            ctrl_snackbar_visible: true,
            dialog_demo: None,
            dialog_focused: None,
            dialog_last_answer: None,
            motion_preference: MotionPreference::System,
            motion_replay_epoch: 0,
            motion_spring_toggled: false,
            motion_surface_epoch: 0,
            motion_slide_direction: SlideDirection::Up,
            motion_presence_open: true,
            modal_demo_count: 0,
            modal_demo_open: true,
            modal_demo_draggable: true,
            modal_demo_resizable: true,
            modal_demo_canvas_clicks: 0,
            modal_demo_geometry: Self::default_modal_demo_geometry(),

            titlebar_dirty: true,
            selection_show_rotate: true,
            selection_rotation_deg: 0.0,
            selection_show_radius: true,
            selection_corner_radius: 16.0,
            selection_active_handle: None,
            selection_anchor_selected: [false, true, false, false],
            island_dock_tool: "select".into(),
            canvas_tool: "select".into(),
            canvas_next: 1,
            canvas_banner: "Storybook preview".into(),
            canvas_marks: vec![("seed".into(), 180.0, 120.0)],
            canvas_redo: Vec::new(),
            canvas_selected: Some("seed".into()),
            canvas_new_modal_open: false,
            canvas_open_modal_open: false,
            canvas_topbar_recent: true,
            island_object_bar: ObjectBarProps::default(),
            objbar_follow_pos: [120.0, 120.0],
            objbar_follow_placement: ObjectBarPlacement::BottomLeft,
            objbar_dash_open: false,
            objbar_stroke_dashed: false,
            objbar_dash_length: 6.0,
            objbar_dash_gap: 4.0,
            canvas_bar_mode: 0,
            island_open_submenu: None,
            island_last_action: "Ready".into(),
            island_source_socket: "color".into(),
            island_target_socket: "fill".into(),
            island_wire_dashed: false,
            island_fill_driven: false,
            node_demo_wires: Self::default_node_demo_wires(),
            node_demo_flow: NodeConnectFlow::Idle,
            node_demo_selected_obj: 0,
            node_demo_cut: None,
            node_demo_hovered_wire: None,
            node_demo_hovered_wire_cursor: None,
            node_demo_obj_positions: Self::default_node_demo_positions(),
            node_demo_obj_drag: None,
            node_demo_active_socket: None,

            ex_node_clicks: 0,
            ex_node_count: 10,
            ex_node_scale: 1.0,
            ex_node_opacity: 0.85,
            ex_node_text: "Hello Duckx".into(),
            ex_node_text_focus: cx.focus_handle(),
            ex_node_bool_switch: true,
            ex_node_bool_check: true,
            ex_node_bool_toggle: false,
            ex_node_mode: Some("multiply".into()),
            ex_node_color: ctrl_color,
            ex_node_color_open: false,
            ex_node_offset: [12.0, 24.0],
            ex_node_offset_linked: false,
            ex_node_xyz: [1.0, 0.5, 0.0],
            ex_node_seg: 0,
            ex_node_range: (0.2, 0.8),
            ex_node_file_path: "assets/sample.png".into(),
            ex_node_file_focus: cx.focus_handle(),
            ex_node_matrix: vec![0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0],
            ex_node_progress: 0.68,
            ex_node_collapsed: false,
            ex_node_bypassed: false,
            ex_node_driven: false,
            ex_node_sec_extended_collapsed: false,
            ex_node_sec_feedback_collapsed: false,
            ex_node_last_action: "Ready".into(),

            settings_props: SettingsModalProps::default(),
            settings_modal_open: true,
            settings_modal_geometry: Self::default_settings_modal_geometry(),
            assets_tab: AssetsTab::Assets,
            assets_open: true,
            find_query: "Floating".into(),
            find_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            find_match_ix: 3,
            find_modal_open: true,
            find_modal_geometry: Self::default_find_modal_geometry(),
            update_modal_phase_ix: 0,
            process_expanded: true,
            process_show_completed: true,

            floating_overlay_kind: None,
            floating_overlay_geometry: Self::default_modal_demo_geometry(),
        }
    }

    pub fn effective_density(&self) -> Density {
        self.density_override
            .unwrap_or_else(|| self.device.default_density())
    }

    pub fn active_entry(&self) -> Option<&ThemeEntry> {
        self.catalog.get(&self.active_theme_id)
    }

    pub fn active_is_read_only(&self) -> bool {
        self.active_entry().is_none_or(ThemeEntry::is_read_only)
    }

    pub fn select_theme(&mut self, id: &str) -> bool {
        if let Some(entry) = self.catalog.get(id).cloned() {
            self.active_theme_id = entry.id;
            self.theme = entry.theme;
            self.theme_name_draft = self.theme.name.clone();
            self.theme_is_dirty = false;
            self.open_color_token = None;
            true
        } else {
            false
        }
    }

    pub fn toggle_light_dark(&mut self) {
        let target = if self.theme.appearance.is_dark() {
            "builtin:duckx-light"
        } else {
            "builtin:duckx-dark"
        };
        self.select_theme(target);
    }

    pub fn refresh_dirty_flag(&mut self) {
        self.theme_is_dirty = match self.active_entry() {
            Some(entry) => {
                entry.theme != self.theme
                    || (!entry.is_read_only() && self.theme_name_draft.trim() != entry.name)
            }
            None => true,
        };
    }

    pub fn reset_active_theme(&mut self) {
        if let Some(entry) = self.active_entry().cloned() {
            self.theme = entry.theme;
            self.theme_name_draft = entry.name;
            self.theme_is_dirty = false;
            self.open_color_token = None;
        }
    }

    pub fn add_saved_color(&mut self, color: Color) -> bool {
        let norm = normalize_palette_color(color);
        if is_builtin_palette_color(norm)
            || self
                .ctrl_saved_colors
                .iter()
                .any(|&existing| same_palette_color(existing, norm))
        {
            return false;
        }
        self.ctrl_saved_colors.push(norm);
        true
    }

    pub fn remove_saved_color(&mut self, color: Color) -> bool {
        if is_builtin_palette_color(color) {
            return false;
        }
        let before = self.ctrl_saved_colors.len();
        self.ctrl_saved_colors
            .retain(|&existing| !same_palette_color(existing, color));
        self.ctrl_saved_colors.len() < before
    }

    pub fn add_saved_gradient(&mut self, gradient: LinearGradient) -> bool {
        let css = gradient.to_css();
        if is_builtin_gradient(&gradient)
            || self
                .ctrl_saved_gradients
                .iter()
                .any(|existing| existing.to_css() == css)
        {
            return false;
        }
        self.ctrl_saved_gradients.push(gradient);
        true
    }

    pub fn remove_saved_gradient(&mut self, gradient: &LinearGradient) -> bool {
        if is_builtin_gradient(gradient) {
            return false;
        }
        let css = gradient.to_css();
        let before = self.ctrl_saved_gradients.len();
        self.ctrl_saved_gradients
            .retain(|existing| existing.to_css() != css);
        self.ctrl_saved_gradients.len() < before
    }

    pub fn theme_editor_props(&self) -> ThemeEditorProps {
        ThemeEditorProps {
            themes: self
                .catalog
                .entries()
                .iter()
                .map(ThemeListItem::from_entry)
                .collect(),
            active_theme_id: Some(SharedString::from(self.active_theme_id.clone())),
            active_is_read_only: self.active_is_read_only(),
            is_dirty: self.theme_is_dirty,
            theme_name_draft: SharedString::from(self.theme_name_draft.clone()),
            active_section: self.theme_editor_section,
            open_color_token: self.open_color_token.clone(),
            custom_palette_colors: self.ctrl_saved_colors.clone(),
            status_message: self.theme_status.clone(),
            user_themes_dir: self
                .catalog
                .user_dir()
                .map(|p| SharedString::from(p.display().to_string())),
        }
    }

    pub fn settings_modal_props(&self) -> SettingsModalProps {
        let mut props = self.settings_props.clone();
        props.motion_preference = self.motion_preference;
        props.theme_editor = self.theme_editor_props();
        props
    }

    pub fn default_node_demo_positions() -> [Point<Pixels>; 3] {
        [
            point(px(18.0), px(44.0)),
            point(px(278.0), px(40.0)),
            point(px(546.0), px(46.0)),
        ]
    }

    pub fn default_node_demo_wires() -> Vec<NodeDemoWire> {
        vec![
            NodeDemoWire {
                source_obj: 0,
                out_key: "corner_r".into(),
                target_obj: 1,
                in_key: "stroke_width".into(),
                ty: SocketTypeUi::Number,
            },
            NodeDemoWire {
                source_obj: 0,
                out_key: "primary_color".into(),
                target_obj: 1,
                in_key: "fill".into(),
                ty: SocketTypeUi::Color,
            },
            NodeDemoWire {
                source_obj: 0,
                out_key: "outline_path".into(),
                target_obj: 1,
                in_key: "clip_mask".into(),
                ty: SocketTypeUi::Path,
            },
        ]
    }

    pub fn connect_node_demo_wire(
        &mut self,
        source_obj: usize,
        out_key: impl Into<SharedString>,
        target_obj: usize,
        in_key: impl Into<SharedString>,
        ty: SocketTypeUi,
        allow_multi: bool,
    ) -> bool {
        if source_obj == target_obj {
            return false;
        }
        let out_key = out_key.into();
        let in_key = in_key.into();
        if self.node_demo_wires.iter().any(|w| {
            w.source_obj == source_obj
                && w.out_key == out_key
                && w.target_obj == target_obj
                && w.in_key == in_key
        }) {
            return false;
        }
        if !allow_multi {
            self.node_demo_wires
                .retain(|w| !(w.target_obj == target_obj && w.in_key == in_key));
        }
        self.node_demo_wires.push(NodeDemoWire {
            source_obj,
            out_key,
            target_obj,
            in_key,
            ty,
        });
        true
    }

    pub fn toggle_node_demo_wire(
        &mut self,
        source_obj: usize,
        out_key: &str,
        target_obj: usize,
        in_key: &str,
        ty: SocketTypeUi,
        allow_multi: bool,
    ) -> bool {
        if let Some(pos) = self.node_demo_wires.iter().position(|w| {
            w.source_obj == source_obj
                && w.out_key.as_ref() == out_key
                && w.target_obj == target_obj
                && w.in_key.as_ref() == in_key
        }) {
            self.node_demo_wires.remove(pos);
            false
        } else {
            self.connect_node_demo_wire(
                source_obj,
                SharedString::from(out_key.to_string()),
                target_obj,
                SharedString::from(in_key.to_string()),
                ty,
                allow_multi,
            );
            true
        }
    }

    pub fn disconnect_node_demo_socket(
        &mut self,
        obj_idx: usize,
        dir: SocketDirectionUi,
        key: &str,
    ) -> usize {
        let before = self.node_demo_wires.len();
        self.node_demo_wires.retain(|w| match dir {
            SocketDirectionUi::Output => !(w.source_obj == obj_idx && w.out_key.as_ref() == key),
            SocketDirectionUi::Input => !(w.target_obj == obj_idx && w.in_key.as_ref() == key),
        });
        before.saturating_sub(self.node_demo_wires.len())
    }

    pub fn reset_example_node(&mut self) {
        self.ex_node_clicks = 0;
        self.ex_node_count = 10;
        self.ex_node_scale = 1.0;
        self.ex_node_opacity = 0.85;
        self.ex_node_text = "Hello Duckx".into();
        self.ex_node_bool_switch = true;
        self.ex_node_bool_check = true;
        self.ex_node_bool_toggle = false;
        self.ex_node_mode = Some("multiply".into());
        self.ex_node_color = self.theme.accent;
        self.ex_node_color_open = false;
        self.ex_node_offset = [12.0, 24.0];
        self.ex_node_offset_linked = false;
        self.ex_node_xyz = [1.0, 0.5, 0.0];
        self.ex_node_seg = 0;
        self.ex_node_range = (0.2, 0.8);
        self.ex_node_file_path = "assets/sample.png".into();
        self.ex_node_matrix = vec![0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0];
        self.ex_node_progress = 0.68;
        self.ex_node_collapsed = false;
        self.ex_node_bypassed = false;
        self.ex_node_driven = false;
        self.ex_node_sec_extended_collapsed = false;
        self.ex_node_sec_feedback_collapsed = false;
        self.ex_node_last_action = "Reset all fields to defaults".into();
    }
}
