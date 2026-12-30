//! # gpui-duckx-desktop
//!
//! Desktop Canvas and Floating Island chrome and Node System UI components (`DESIGN.md` §9.2).
//! Depends only on `gpui-duckx-theme` and `gpui-duckx-primitives` (zero application-core coupling).

pub mod ai_providers;
pub mod canvas;
pub mod canvas_ascii;
mod canvas_clip_mask;
pub mod canvas_color_palette;
pub mod canvas_comic;
pub mod canvas_copy_files;
pub mod canvas_document;
pub mod canvas_scheduled_tasks;
pub mod canvas_todo;
pub mod clamped_image;
mod code_highlight;
pub mod context_menu;
pub mod dialog_host;
pub mod flow;
pub mod modals;
pub mod models_plugins;
pub mod node_card;
pub mod node_fields;
pub mod nodes;
pub mod object_bar;
pub mod object_bar_items;
pub mod plugin_ui;
pub mod process_manager;
pub mod selection;
pub mod shortcuts;
pub mod theme_editor;
pub mod title_bar;
pub mod tool_dock;
pub mod update_modal;
pub mod workspace;

pub use ai_providers::{
    AiKeyStatus, AiProtocolOption, AiProviderOption, AiProvidersEvent, AiProvidersEventCallback,
    AiProvidersPanel, AiProvidersProps, AiStatusTone,
};
pub use canvas::{
    CanvasFillRule, CanvasFlow, CanvasGrid, CanvasHitMask, CanvasImageLoading, CanvasLabel,
    CanvasLabelVectorRun, CanvasLine, CanvasOutline, CanvasOutlineContour, CanvasOutlinePoint,
    CanvasPointer, CanvasShape, CanvasStage, CanvasStroke, CanvasStrokeAlign, CanvasStrokeCap,
    CanvasStrokeJoin, CanvasTextAlign, CanvasTextSpan, PointerButton, hit_test_shapes,
};
pub use canvas_ascii::{
    AsciiArtboardLayout, AsciiHitZone, AsciiLayerHandle, CanvasAsciiArtboard,
};
pub use canvas_comic::{CanvasComicGrid, CanvasComicPanel, CanvasComicPanelImage};
pub use canvas_copy_files::{
    COPY_FILES_COLLAPSED_ZOOM_THRESHOLD, COPY_FILES_OPEN_MODAL_ICON,
    COPY_FILES_WIDGET_LIST_OVERSCAN, CanvasCopyFiles, CanvasCopyFilesPreviewEntry,
    CanvasCopyFilesStatus, CanvasCopyFilesSummaryStatus, CopyFilesHitZone, CopyFilesLayout,
    CopyFilesRowLayout, copy_files_list_window,
};
pub use canvas_document::{
    CanvasDocument, CanvasDocumentKind, DocumentHeaderAction, DocumentHeaderLayout, MarkdownStyle,
    highlight_code_line, markdown_blocks, parse_inline_markdown_runs,
};
pub use canvas_scheduled_tasks::{
    CanvasScheduledBar, CanvasScheduledContextGroup, CanvasScheduledTask, CanvasScheduledTasks,
    CanvasScheduledTickLabel, SCHEDULED_COLLAPSED_ZOOM_THRESHOLD, ScheduledBarLayout,
    ScheduledTaskRowLayout, ScheduledTasksHitZone, ScheduledTasksLayout,
};
pub use canvas_color_palette::{
    CanvasColorPalette, CanvasPaletteSwatch, ColorPaletteHitZone, ColorPaletteLayout,
    PaletteSwatchLayout,
};
pub use canvas_todo::{
    CanvasTodoList, CanvasTodoTask, TODO_COLLAPSED_ZOOM_THRESHOLD, TODO_DETAIL_PLACEHOLDER,
    TodoHitZone, TodoListLayout, TodoTaskRowLayout,
};
pub use clamped_image::{
    ClampedImage, clamped_content_size, clamped_image_bounds, paint_clamped_image,
    paint_clamped_image_frame,
};
pub use context_menu::{ContextMenu, ContextMenuIconAction, ContextMenuItem};
pub use dialog_host::{
    DuckxPromptView, dialog_buttons_for_prompt, dialog_level_for_prompt, install_dialog_prompts,
};
pub use flow::{FlowLabelChip, FlowPointerPin, FlowPortDots, flow_pin_origin};
pub use modals::{
    AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab, FindModal, NewDocumentModal,
    OpenDocumentModal, RecentDocumentEntry, RecoveryModal, RecoveryModalEntry, SettingsAboutProps,
    SettingsModal, SettingsModalProps, SettingsTab, UpdateStatusTone,
};
pub use models_plugins::{
    AddonHealthUi, AddonsPanel, AddonsSection, ExtraModelPathProps, InstalledAddonProps,
    LoadedVramModelProps, ModelEntryProps, ModelsPluginsEvent, ModelsPluginsEventCallback,
    ModelsPluginsPanel, ModelsPluginsProps, ModelsPluginsSection, PackageHealthUi,
    RuntimePackageProps, ToolBindingOption, ToolBindingProps, WorkflowPresetProps,
};
pub use node_card::{NodeCard, NodeFlowState, NodeFrameResize};
pub use node_fields::{
    NodeBool, NodeBoolStyle, NodeButton, NodeColor, NodeCustom, NodeDisplay, NodeDivider,
    NodeDropdown, NodeField, NodeFieldContextMenu, NodeFieldLayout, NodeFileFilter, NodeFilePath,
    NodeFloat, NodeFloatPresentation, NodeInt, NodeItem, NodeMatrix, NodePreview, NodeProgress,
    NodeRange, NodeRow, NodeSection, NodeSegmented, NodeStatus, NodeStatusKind, NodeString,
    NodeVector, clamp_range_max, clamp_range_min,
};
pub use nodes::{
    DrivenBadge, NODE_COLLAPSED_ZOOM_THRESHOLD, NodeConnectFlow, NodeFlowTargetAction,
    NodeSocketOverlay, NodeWireCut, SocketDefUi, SocketDirectionUi, SocketPicker, SocketStack,
    SocketTypeUi, WIRE_CUT_MIN_SLASH_PX, WIRE_HIT_TOLERANCE_PX, WireCutOverlay, WirePreview,
    WireTooltip, WireTooltipHorizontal, WireTooltipPlacement, socket_picker_at_cursor,
    socket_picker_height, socket_picker_position, socket_stack_bounds,
    socket_stack_bounds_with_width, socket_stack_size, socket_stack_size_with_width,
    socket_wire_anchor, socket_wire_anchor_by_key, socket_wire_anchor_by_key_with_width,
    socket_wire_anchor_with_width, wire_bezier_controls, wire_bezier_point, wire_hit_test,
    wire_intersects_segment, wire_segment_intersection, wire_tooltip_height, wire_tooltip_placement,
};
pub use object_bar::{
    ObjectBar, ObjectBarFollow, ObjectBarFollowLayout, ObjectBarPlacement, ObjectBarProps,
    compute_object_bar_follow_layout,
};
pub use object_bar_items::{
    ObjectBarBadge, ObjectBarButton, ObjectBarColor, ObjectBarCustom, ObjectBarDropdown,
    ObjectBarGroup, ObjectBarItem, ObjectBarNumber, ObjectBarPopover, ObjectBarSlider,
    ObjectBarText,
};
pub use plugin_ui::{
    PluginFloatingPanelProps, PluginFormModalProps, PluginUiEvent, PluginUiEventCallback,
    PluginUiWidgetProps, plugin_floating_panel, plugin_form_modal,
};
pub use process_manager::{ProcessItem, ProcessManager, ProcessStatus};
pub use selection::{
    CanvasHandle, HandleShape, ScaleHandle, SelectionHandle, SelectionMarquee, SelectionOverlay,
};
pub use shortcuts::{ShortcutEntry, default_shortcuts};
pub use theme_editor::{
    ThemeEditor, ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus,
    ThemeListItem,
};
pub use title_bar::WindowTitleBar;
pub use tool_dock::{ToolDock, ToolGroup, ToolItem};
pub use update_modal::{UpdateModal, UpdateModalPhase};
pub use workspace::{
    BookmarkEntry, CanvasGesture, CanvasLineEndpoint, CanvasSelection, CanvasWorkspace,
    GestureKeys, canvas_safe_insets,
};
