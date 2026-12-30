//! # gpui-duckx
//!
//! A reusable **Canvas & Floating Island** UI kit for [GPUI](https://www.gpui.rs/),
//! built on design tokens and the Nested Curves Frame System (`R_outer = R_inner + padding`).
//!
//! Modeled as an umbrella facade crate (similar to `gpui-kit`):
//! - [`theme`] (`gpui-duckx-theme`) — platform-agnostic tokens, Frame System, Density, JSON themes
//! - [`primitives`] (`gpui-duckx-primitives`) — `Frame`, `Island`, `Button`, inputs, `ColorPicker`, overlays
//! - [`desktop`] (`gpui-duckx-desktop`, feature `desktop`, enabled by default) — `WindowTitleBar`, `ToolDock`, `ObjectBar`, `ContextMenu`, selection chrome, node socket UI, modals
//!
//! ## Quick Start
//!
//! ```no_run
//! use gpui::App;
//! use gpui_duckx::prelude::*;
//!
//! fn setup(cx: &mut App) {
//!     gpui_duckx::init(cx);
//! }
//! ```

#[cfg(feature = "desktop")]
pub use gpui_duckx_desktop as desktop;
pub use gpui_duckx_primitives as primitives;
pub use gpui_duckx_theme as theme;

// Theme & design tokens (`gpui-duckx-theme`)
pub use gpui_duckx_theme::scale::layout as chrome_layout;
pub use gpui_duckx_theme::{
    ACCENT_PALETTE, AppConfig, Appearance, CatalogIssue, Color, ColorFill, ColorParseError,
    ConicGradient, ControlSizes, DEFAULT_CAMERA_SMOOTHNESS, DEFAULT_FREEFORM_FALLOFF, Density,
    DiamondGradient, Elevation,
    FrameRuleInputs, FrameSpec, FrameTier, FrameTokens,
    FrameViolation, FreeformGradient, FreeformPoint, GradientSpread, GradientStop, GridStyle,
    LinearGradient, LoadWarning,
    MAX_FREEFORM_FALLOFF, MAX_FREEFORM_POINTS, MAX_GRADIENT_STOPS, MIN_FREEFORM_FALLOFF,
    MIN_FREEFORM_POINTS, MIN_GRADIENT_STOPS,
    MONO_FONT_FAMILY, Motion, MotionDuration,
    MotionPreference, NodeTokens, RadialGradient, ShadowSpec, SocketColors, SocketStackTokens,
    TOKENS, TextSize, Theme, ThemeCatalog, ThemeEntry, ThemeLoad, ThemeOverride, ThemeOverrides,
    ThemeSource, ThemeSwatches, TokenInfo, TokenKind, TokenValue, UI_FONT_FAMILY, UserColorPalette,
    VectorAxisColors, accent_palette, builtin_presets, builtin_themes_dir, is_builtin_gradient,
    is_builtin_palette_color, load_theme_file, normalize_palette_color, parse_theme,
    preset_gradients, preset_radial_gradients, same_palette_color, sanitize_camera_smoothness,
    sanitize_custom_colors,
    sanitize_custom_gradients,
    save_theme_file, slugify_theme_name, to_json_string, token_info,
};

// Shared GPUI primitives (`gpui-duckx-primitives`)
pub use gpui_duckx_primitives::begin_activatable_frame;
pub use gpui_duckx_primitives::{
    ActiveColorDrop, Axis, Badge, Button, ButtonLayout, ButtonSize, ButtonVariant, Checkbox,
    ColorPicker, ColorWheel, Column,
    Combobox, ComboboxCancelCallback, ComboboxDynamicItemsCallback, ComboboxFavoriteCallback,
    ComboboxOpenCallback, ComboboxSelectCallback, CurveEditor, CurveHistogram, DEFAULT_SLIDE_DISTANCE_PX, Dialog, DialogButton,
    DialogButtonRole,
    DialogFooterLayout, DialogIndexCallback, DialogKeyAction, DialogLevel, Divider,
    DividerOrientation, Dropdown, DropdownItem, DropdownOption, FilesystemAssets, FillPreview,
    Frame, Icon, IconSize, IconVariant, InteractionState, Island, MONO_FONT_DIR, Modal,
    ModalBackdrop, ModalDrag, ModalDragKind, ModalGeometry, NumberInput, PALETTE_NEUTRALS,
    PALETTE_PASTELS, PALETTE_VIVID, Popover, PopoverPlacement, PresencePhase, ProgressBar, Row,
    ScrollEdgeFade, ScrollEdgeOpacity,
    Scrollbar, ScrollbarAxis, ScrollbarThumbMetrics, ScrollbarVisibility, SegmentedControl,
    SegmentedOption, SegmentedOrientation, SlideDirection, Slider, Snackbar, SnackbarKind,
    SpringPreset, Submenu, SubmenuAction,
    SubmenuChangeCallback, SubmenuCloseCallback, SubmenuItem, SubmenuSelectCallback, SurfaceKind, SwatchGrid, Switch,
    Text, TextInput, TextTone, ToggleButton, Tooltip, TooltipPlacement, TooltipView, UI_FONT_DIR,
    UiTheme, VectorInput, VectorOrientation, apply_motion_preference, compute_popover_origin,
    compute_scrollbar_thumb, cycle_focus, dialog_key_action, ease_in_cubic, ease_in_out_cubic,
    ease_out_cubic, ease_out_quart, elevation_shadows, enter_animation, enter_slide_offset,
    exit_animation, is_translucent_color, is_translucent_surface, load_ui_fonts, motion_duration,
    paint_color_fill, paint_conic_gradient, paint_diamond_gradient, paint_freeform_gradient,
    paint_linear_gradient, paint_radial_gradient, resolve_cancel_button,
    resolve_default_button,
    resolve_theme, scroll_edge_fade_strengths, scroll_edge_item_opacity,
    scroll_offset_for_thumb_position, set_ui_theme, shadow_from_spec, step_presence_phase,
    sync_system_motion_preference, synced_loop_animation, system_prefers_reduced_motion, to_hsla,
    to_rgba, ui_theme, use_presence, with_enter_motion, with_exit_motion, with_presence_motion,
};

// Desktop Canvas & Floating Island chrome (`gpui-duckx-desktop`)
#[cfg(feature = "desktop")]
pub use gpui_duckx_desktop::{
    AiKeyStatus, AiProtocolOption, AiProviderOption, AiProvidersEvent, AiProvidersEventCallback,
    AiProvidersPanel, AiProvidersProps, AiStatusTone, AddonsPanel, AddonsSection, AsciiArtboardLayout, AsciiHitZone, AsciiLayerHandle,
    AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab, BookmarkEntry,
    COPY_FILES_COLLAPSED_ZOOM_THRESHOLD, COPY_FILES_OPEN_MODAL_ICON,
    COPY_FILES_WIDGET_LIST_OVERSCAN, CanvasAsciiArtboard, CanvasComicGrid, CanvasComicPanel,
    CanvasComicPanelImage, CanvasColorPalette, CanvasCopyFiles, CanvasCopyFilesPreviewEntry, CanvasCopyFilesStatus,
    CanvasCopyFilesSummaryStatus, CanvasDocument, CanvasDocumentKind, CanvasFillRule, CanvasFlow,
    CanvasGesture, CanvasGrid, CanvasHandle, CanvasHitMask, CanvasImageLoading, CanvasLabel,
    CanvasLabelVectorRun, CanvasLine, CanvasLineEndpoint, CanvasOutline, CanvasOutlineContour,
    CanvasOutlinePoint, CanvasPaletteSwatch, CanvasPointer, CanvasScheduledBar, CanvasScheduledContextGroup,
    CanvasScheduledTask, CanvasScheduledTasks, CanvasScheduledTickLabel, CanvasSelection,
    CanvasShape, CanvasStage, CanvasStroke, CanvasStrokeAlign, CanvasStrokeCap, CanvasStrokeJoin,
    CanvasTextAlign, CanvasTextSpan, CanvasTodoList, CanvasTodoTask, CanvasWorkspace, ClampedImage,
    ColorPaletteHitZone, ColorPaletteLayout, ContextMenu, ContextMenuIconAction, ContextMenuItem, CopyFilesHitZone, CopyFilesLayout, CopyFilesRowLayout,
    DocumentHeaderAction, DocumentHeaderLayout, DrivenBadge, DuckxPromptView, ExtraModelPathProps,
    FindModal, FlowLabelChip, FlowPointerPin, FlowPortDots, GestureKeys, HandleShape,
    AddonHealthUi, InstalledAddonProps, LoadedVramModelProps, MarkdownStyle, ModelEntryProps,
    ModelsPluginsEvent, ModelsPluginsEventCallback, ModelsPluginsPanel, ModelsPluginsProps,
    ModelsPluginsSection, PackageHealthUi, RuntimePackageProps,
    NODE_COLLAPSED_ZOOM_THRESHOLD, NewDocumentModal, NodeBool, NodeBoolStyle, NodeButton, NodeCard,
    NodeColor, NodeConnectFlow, NodeCustom, NodeDisplay, NodeDivider, NodeDropdown, NodeField,
    NodeFieldContextMenu, NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat,
    NodeFloatPresentation, NodeFlowState, NodeFlowTargetAction, NodeFrameResize, NodeInt, NodeItem,
    NodeMatrix, NodePreview, NodeProgress, NodeRange, NodeRow, NodeSection, NodeSegmented,
    NodeSocketOverlay, NodeStatus, NodeStatusKind, NodeString, NodeVector, NodeWireCut, ObjectBar,
    ObjectBarBadge, ObjectBarButton, ObjectBarColor, ObjectBarCustom, ObjectBarDropdown,
    ObjectBarFollow, ObjectBarFollowLayout, ObjectBarGroup, ObjectBarItem, ObjectBarNumber,
    ObjectBarPlacement, ObjectBarPopover, ObjectBarProps, ObjectBarSlider, ObjectBarText,
    OpenDocumentModal, PaletteSwatchLayout, PluginFloatingPanelProps, PluginFormModalProps, PluginUiEvent,
    PluginUiEventCallback, PluginUiWidgetProps, PointerButton, ProcessItem, ProcessManager,
    ProcessStatus,
    RecentDocumentEntry, RecoveryModal, RecoveryModalEntry, SCHEDULED_COLLAPSED_ZOOM_THRESHOLD, ScaleHandle, ScheduledBarLayout,
    ScheduledTaskRowLayout, ScheduledTasksHitZone, ScheduledTasksLayout, SelectionHandle,
    SelectionMarquee, SelectionOverlay, SettingsAboutProps, SettingsModal, SettingsModalProps,
    SettingsTab, ShortcutEntry, SocketDefUi, SocketDirectionUi, SocketPicker, SocketStack, SocketTypeUi,
    TODO_COLLAPSED_ZOOM_THRESHOLD, TODO_DETAIL_PLACEHOLDER, ThemeEditor, ThemeEditorEvent,
    ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus, ThemeListItem, TodoHitZone,
    TodoListLayout, TodoTaskRowLayout, ToolBindingOption, ToolBindingProps, ToolDock, ToolGroup,
    ToolItem, UpdateModal, UpdateModalPhase, UpdateStatusTone, WIRE_CUT_MIN_SLASH_PX,
    WIRE_HIT_TOLERANCE_PX, WindowTitleBar, WireCutOverlay, WirePreview, WireTooltip,
    WireTooltipHorizontal, WireTooltipPlacement, WorkflowPresetProps, canvas_safe_insets,
    clamp_range_max,
    clamp_range_min, clamped_content_size, clamped_image_bounds, compute_object_bar_follow_layout,
    copy_files_list_window, default_shortcuts, dialog_buttons_for_prompt, dialog_level_for_prompt, flow_pin_origin,
    highlight_code_line, hit_test_shapes, install_dialog_prompts, markdown_blocks,
    paint_clamped_image, paint_clamped_image_frame, parse_inline_markdown_runs,
    plugin_floating_panel, plugin_form_modal, socket_picker_at_cursor, socket_picker_height,
    socket_picker_position, socket_stack_bounds, socket_stack_bounds_with_width, socket_stack_size,
    socket_stack_size_with_width, socket_wire_anchor, socket_wire_anchor_by_key,
    socket_wire_anchor_by_key_with_width, socket_wire_anchor_with_width, wire_bezier_controls,
    wire_bezier_point, wire_hit_test, wire_intersects_segment, wire_segment_intersection,
    wire_tooltip_height,
    wire_tooltip_placement,
};

/// Initializes `gpui-duckx` with the default theme (`Duckx Light`) and [`Density::Desktop`].
pub fn init(cx: &mut gpui::App) {
    init_with(cx, Theme::duckx_light(), Density::Desktop);
}

/// Initializes `gpui-duckx` with an explicit initial [`Theme`] and [`Density`].
///
/// Also registers the bundled UI fonts (`Google Sans`) once per `App`.
pub fn init_with(cx: &mut gpui::App, theme: Theme, density: Density) {
    if let Err(err) = load_ui_fonts(cx) {
        log::warn!("gpui-duckx: failed to load bundled UI fonts: {err:#}");
    }
    sync_system_motion_preference(cx);
    set_ui_theme(cx, theme, density);
}

/// Convenient prelude for downstream applications (`use gpui_duckx::prelude::*;`).
pub mod prelude {
    pub use crate::{
        ActiveColorDrop, AppConfig, Appearance, Axis, Badge, Button, ButtonLayout, ButtonSize,
        ButtonVariant, Checkbox, Color, ColorFill, ColorPicker, ColorWheel, Column, Combobox,
        ConicGradient,
        ControlSizes, CurveEditor, CurveHistogram,
        DEFAULT_CAMERA_SMOOTHNESS, DEFAULT_SLIDE_DISTANCE_PX, Density, Dialog,
        DialogButton, DialogButtonRole, DialogLevel, DiamondGradient, Divider, DividerOrientation,
        Dropdown, DropdownItem, DropdownOption, Elevation, FilesystemAssets, FillPreview, Frame,
        FrameRuleInputs, FrameSpec, FrameTier, FrameTokens, FreeformGradient, FreeformPoint,
        GradientSpread, GradientStop, GridStyle, Icon, IconSize, IconVariant, InteractionState,
        Island, LinearGradient,
        MAX_FREEFORM_POINTS, MAX_GRADIENT_STOPS, MIN_FREEFORM_POINTS, MIN_GRADIENT_STOPS,
        MONO_FONT_DIR, MONO_FONT_FAMILY, Modal,
        ModalBackdrop, ModalDrag, ModalDragKind, ModalGeometry, Motion, MotionDuration,
        MotionPreference, NodeTokens, NumberInput, Popover, PopoverPlacement, PresencePhase,
        ProgressBar, RadialGradient, Row, ScrollEdgeFade, ScrollEdgeOpacity, Scrollbar,
        ScrollbarAxis, ScrollbarThumbMetrics,
        ScrollbarVisibility, SegmentedControl, SegmentedOption, SegmentedOrientation,
        SlideDirection, Slider, Snackbar, SnackbarKind, SocketColors, SocketStackTokens,
        SpringPreset, Submenu, SubmenuAction,
        SubmenuChangeCallback, SubmenuCloseCallback, SubmenuItem, SubmenuSelectCallback, SurfaceKind, SwatchGrid, Switch,
        Text, TextInput, TextSize, TextTone, Theme, ThemeCatalog, ThemeEntry, ThemeOverride,
        ThemeOverrides, ThemeSource, ThemeSwatches, ToggleButton, Tooltip, TooltipPlacement,
        TooltipView, UI_FONT_FAMILY, UiTheme, UserColorPalette, VectorAxisColors, VectorInput,
        VectorOrientation, apply_motion_preference, builtin_presets, builtin_themes_dir,
        chrome_layout, compute_popover_origin, compute_scrollbar_thumb, ease_in_cubic,
        ease_in_out_cubic, ease_out_cubic, ease_out_quart, elevation_shadows, enter_animation,
        enter_slide_offset, exit_animation, is_builtin_gradient, is_builtin_palette_color,
        is_translucent_color, is_translucent_surface, load_ui_fonts, motion_duration,
        normalize_palette_color, paint_color_fill, paint_conic_gradient, paint_diamond_gradient,
        paint_freeform_gradient, paint_linear_gradient, paint_radial_gradient,
        preset_gradients, preset_radial_gradients,
        resolve_theme, same_palette_color, sanitize_camera_smoothness, sanitize_custom_colors, sanitize_custom_gradients,
        scroll_edge_fade_strengths, scroll_edge_item_opacity,
        scroll_offset_for_thumb_position, set_ui_theme, shadow_from_spec, step_presence_phase,
        sync_system_motion_preference, synced_loop_animation, system_prefers_reduced_motion,
        to_hsla, to_rgba, ui_theme, use_presence, with_enter_motion, with_exit_motion,
        with_presence_motion,
    };

    #[cfg(feature = "desktop")]
    pub use crate::{
        AiKeyStatus, AiProtocolOption, AiProviderOption, AiProvidersEvent,
        AiProvidersEventCallback, AiProvidersPanel, AiProvidersProps, AiStatusTone, AddonsPanel,
        AddonsSection, AsciiArtboardLayout, AsciiHitZone, AsciiLayerHandle, AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab,
        BookmarkEntry, COPY_FILES_COLLAPSED_ZOOM_THRESHOLD, COPY_FILES_OPEN_MODAL_ICON,
        COPY_FILES_WIDGET_LIST_OVERSCAN, CanvasAsciiArtboard, CanvasComicGrid, CanvasComicPanel,
        CanvasComicPanelImage, CanvasColorPalette, CanvasCopyFiles, CanvasCopyFilesPreviewEntry, CanvasCopyFilesStatus,
        CanvasCopyFilesSummaryStatus, CanvasDocument, CanvasDocumentKind, CanvasFillRule,
        CanvasFlow, CanvasGesture, CanvasGrid, CanvasHandle, CanvasHitMask, CanvasImageLoading,
        CanvasLabel, CanvasLabelVectorRun, CanvasLine, CanvasLineEndpoint, CanvasOutline,
        CanvasOutlineContour, CanvasOutlinePoint, CanvasPaletteSwatch, CanvasPointer, CanvasScheduledBar,
        CanvasScheduledContextGroup, CanvasScheduledTask, CanvasScheduledTasks,
        CanvasScheduledTickLabel, CanvasSelection, CanvasShape, CanvasStage, CanvasStroke,
        CanvasStrokeAlign, CanvasStrokeCap, CanvasStrokeJoin, CanvasTextAlign, CanvasTextSpan,
        CanvasTodoList, CanvasTodoTask, CanvasWorkspace, ClampedImage, ColorPaletteHitZone,
        ColorPaletteLayout, ContextMenu, PaletteSwatchLayout,
        ContextMenuIconAction, ContextMenuItem, CopyFilesHitZone, CopyFilesLayout, CopyFilesRowLayout,
        DocumentHeaderAction, DocumentHeaderLayout, DrivenBadge, DuckxPromptView,
        ExtraModelPathProps, FindModal, FlowLabelChip, FlowPointerPin, FlowPortDots, GestureKeys,
        AddonHealthUi, HandleShape, InstalledAddonProps, LoadedVramModelProps, MarkdownStyle,
        ModelEntryProps, ModelsPluginsEvent, ModelsPluginsEventCallback, ModelsPluginsPanel,
        ModelsPluginsProps, ModelsPluginsSection, PackageHealthUi, RuntimePackageProps, NODE_COLLAPSED_ZOOM_THRESHOLD, NewDocumentModal, NodeBool, NodeBoolStyle, NodeButton,
        NodeCard, NodeColor, NodeConnectFlow, NodeCustom, NodeDisplay, NodeDivider, NodeDropdown,
        NodeField, NodeFieldContextMenu, NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat,
        NodeFloatPresentation, NodeFlowState, NodeFlowTargetAction, NodeFrameResize, NodeInt,
        NodeItem, NodeMatrix, NodePreview, NodeProgress, NodeRange, NodeRow, NodeSection,
        NodeSegmented, NodeSocketOverlay, NodeStatus, NodeStatusKind, NodeString, NodeVector,
        NodeWireCut, ObjectBar, ObjectBarBadge, ObjectBarButton, ObjectBarColor, ObjectBarCustom,
        ObjectBarDropdown, ObjectBarFollow, ObjectBarFollowLayout, ObjectBarGroup, ObjectBarItem,
        ObjectBarNumber, ObjectBarPlacement, ObjectBarPopover, ObjectBarProps, ObjectBarSlider,
        ObjectBarText, OpenDocumentModal, PointerButton, ProcessItem, ProcessManager,
        ProcessStatus, RecentDocumentEntry, RecoveryModal, RecoveryModalEntry, SCHEDULED_COLLAPSED_ZOOM_THRESHOLD, ScaleHandle,
        ScheduledBarLayout, ScheduledTaskRowLayout, ScheduledTasksHitZone, ScheduledTasksLayout,
        SelectionHandle, SelectionMarquee, SelectionOverlay, SettingsAboutProps, SettingsModal,
        SettingsModalProps, SettingsTab, ShortcutEntry, SocketDefUi, SocketDirectionUi, SocketPicker, SocketStack,
        SocketTypeUi, TODO_COLLAPSED_ZOOM_THRESHOLD, TODO_DETAIL_PLACEHOLDER, ThemeEditor,
        ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus, ThemeListItem,
    TodoHitZone, TodoListLayout, TodoTaskRowLayout, ToolBindingOption, ToolBindingProps, ToolDock,
    ToolGroup, ToolItem, UpdateModal, UpdateModalPhase, UpdateStatusTone,
    WIRE_CUT_MIN_SLASH_PX, WIRE_HIT_TOLERANCE_PX, WindowTitleBar, WireCutOverlay, WirePreview,
    WireTooltip, WireTooltipHorizontal, WireTooltipPlacement, WorkflowPresetProps, canvas_safe_insets, clamp_range_max,
        clamp_range_min, clamped_content_size, clamped_image_bounds,
        compute_object_bar_follow_layout, copy_files_list_window, default_shortcuts, flow_pin_origin,
        highlight_code_line, hit_test_shapes, install_dialog_prompts, markdown_blocks,
        paint_clamped_image, paint_clamped_image_frame, parse_inline_markdown_runs, socket_picker_at_cursor,
        socket_picker_height, socket_picker_position, socket_stack_bounds,
        socket_stack_bounds_with_width, socket_stack_size, socket_stack_size_with_width,
        socket_wire_anchor, socket_wire_anchor_by_key, socket_wire_anchor_by_key_with_width,
        socket_wire_anchor_with_width, wire_bezier_controls, wire_bezier_point, wire_hit_test,
        wire_intersects_segment, wire_segment_intersection, wire_tooltip_height,
        wire_tooltip_placement,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_dialog() {
        use prelude::{Dialog, DialogButton, DialogButtonRole, DialogLevel, ModalBackdrop};
        let _ = (Dialog::new("d", "Title"), ModalBackdrop::new("b"));
        assert_eq!(
            DialogButton::destructive("Delete").role,
            DialogButtonRole::Destructive
        );
        assert_eq!(DialogLevel::Warning.icon_name(), "alert-triangle");
        assert_eq!(chrome_layout::DIALOG_WIDTH, 400.0);
        assert_eq!(
            resolve_cancel_button(&[DialogButton::cancel("x")], None),
            Some(0)
        );
    }

    #[test]
    fn reexports_theme_and_chrome_layout() {
        let dark = Theme::duckx_dark();
        assert!(dark.frame.is_valid());
        let sizes = Density::Desktop.sizes();
        assert_eq!(sizes.button_sm, 22.0);
        assert_eq!(sizes.button_md, 28.0);
        assert_eq!(sizes.button_lg, 34.0);
        assert_eq!(sizes.icon_button, 34.0);
        assert_eq!(chrome_layout::title_bar_height(), 48.0);
    }

    #[test]
    fn prelude_exposes_core_types() {
        let tier = prelude::FrameTier::Large;
        let dark = prelude::Theme::duckx_dark();
        assert_eq!(dark.frame.radius(tier), 18.0);
        assert_eq!(prelude::UI_FONT_FAMILY, "Google Sans");
        assert_eq!(prelude::ButtonSize::default(), prelude::ButtonSize::Large);
    }

    #[test]
    fn prelude_exposes_theme_catalog_and_frame_rules() {
        let catalog = prelude::ThemeCatalog::builtins_only();
        assert_eq!(catalog.builtins().count(), prelude::builtin_presets().len());
        let rules = prelude::FrameRuleInputs {
            small_radius: 8.0,
            medium_padding: 6.0,
            large_padding: 10.0,
            radius_min: 2.0,
        };
        let frame = prelude::FrameTokens::from_rules(rules);
        assert!(frame.is_valid());
        assert_eq!(frame.large.radius, 24.0);
    }

    #[test]
    fn prelude_exposes_motion_foundation() {
        assert_eq!(prelude::MotionDuration::Base.label(), "Base");
        assert_eq!(prelude::MotionPreference::System.label(), "System");
        assert_eq!(prelude::SpringPreset::Snappy.label(), "Snappy");
        assert_eq!(prelude::SlideDirection::Up.label(), "Up");
        assert_eq!(prelude::ease_out_cubic(0.0), 0.0);
        assert_eq!(prelude::ease_out_cubic(1.0), 1.0);
    }

    #[test]
    fn prelude_exposes_gradient_types() {
        let g = prelude::LinearGradient::two_stop(
            135.0,
            prelude::Color::hex(0xf7995e),
            prelude::Color::hex(0xf38ba8).with_alpha(0.25),
        );
        let fill = prelude::ColorFill::from(g);
        assert!(fill.is_gradient());
        assert_eq!(prelude::preset_gradients().len(), 8);
    }

    #[test]
    fn prelude_exposes_modal_geometry() {
        let vp = gpui::size(gpui::px(1200.0), gpui::px(800.0));
        let mut geom = prelude::ModalGeometry::centered(
            vp,
            gpui::size(gpui::px(480.0), gpui::px(320.0)),
            gpui::size(gpui::px(300.0), gpui::px(200.0)),
        );
        geom.begin_drag(
            prelude::ModalDragKind::Move,
            gpui::point(gpui::px(400.0), gpui::px(300.0)),
        );
        geom.update_drag(gpui::point(gpui::px(440.0), gpui::px(330.0)), vp);
        assert!(geom.is_dragging());
        geom.end_drag();
        assert!(!geom.is_dragging());
    }

    #[test]
    fn prelude_exposes_dropdown_types() {
        let opt = prelude::DropdownOption::new("normal", "Normal").icon("circle");
        let items = vec![
            prelude::DropdownItem::group("Blend"),
            prelude::DropdownItem::from(opt.clone()),
            prelude::DropdownItem::separator(),
            prelude::DropdownItem::option("multiply", "Multiply"),
        ];
        let _dd = prelude::Dropdown::new("dd-opts", vec![opt], Some("normal".into()));
        let _dd_items = prelude::Dropdown::from_items("dd-items", items, Some("multiply".into()))
            .searchable(true)
            .clearable(true)
            .compact();
        let _combo = prelude::Combobox::new(
            "combo",
            vec![prelude::DropdownOption::new("invert", "Invert")],
            None,
        )
        .placeholder("Search…")
        .expanded(true)
        .autofocus(true);
    }

    #[test]
    fn prelude_exposes_popover_types() {
        let _pop = prelude::Popover::new("pop-test")
            .placement(prelude::PopoverPlacement::TopCenter)
            .frame(prelude::Frame::medium().row())
            .open(false);
        assert_eq!(
            prelude::PopoverPlacement::TopCenter.opposite(),
            prelude::PopoverPlacement::BottomCenter
        );
    }

    #[test]
    fn prelude_exposes_scrollbar_types() {
        let handle = gpui::ScrollHandle::new();
        let _sb = prelude::Scrollbar::vertical("sb-test", &handle)
            .axis(prelude::ScrollbarAxis::Both)
            .visibility(prelude::ScrollbarVisibility::Auto);
        assert!(prelude::compute_scrollbar_thumb(200.0, 400.0, -50.0, 32.0).is_some());
        assert_eq!(
            prelude::scroll_offset_for_thumb_position(0.0, 200.0, 50.0, 400.0),
            0.0
        );
    }

    #[test]
    fn prelude_exposes_submenu_types() {
        let items = vec![
            prelude::SubmenuItem::section("Shapes"),
            prelude::SubmenuItem::action("rect", "Rectangle")
                .icon("square")
                .shortcut("R"),
            prelude::SubmenuItem::separator(),
            prelude::SubmenuItem::from(
                prelude::SubmenuAction::new("ellipse", "Ellipse").icon("circle"),
            ),
        ];
        let _sub = prelude::Submenu::new("sub-test", items)
            .empty_text("No items")
            .open(false);
        assert_eq!(prelude::chrome_layout::SUBMENU_WIDTH, 220.0);
        assert_eq!(prelude::chrome_layout::SUBMENU_MAX_HEIGHT, 320.0);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_tool_item_submenu() {
        let item = prelude::ToolItem::new("shapes", "Shapes", "circle-square").submenu(vec![
            prelude::SubmenuItem::action("rect", "Rectangle")
                .icon("square")
                .shortcut("R"),
        ]);
        assert!(item.has_submenu());
        assert_eq!(item.resolved_icon("rect").as_ref(), "square");
        assert_eq!(item.resolved_icon("select").as_ref(), "circle-square");
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_canvas_handles_and_composable_object_bar() {
        use gpui::{Bounds, point, px, size};
        let _sq = prelude::CanvasHandle::square();
        let _ci = prelude::CanvasHandle::circle();
        let _an = prelude::CanvasHandle::anchor(true).shape(prelude::HandleShape::Square);
        let _sel = prelude::SelectionHandle::Scale(prelude::ScaleHandle::NorthWest);
        let anchor = Bounds::new(point(px(100.0), px(100.0)), size(px(120.0), px(80.0)));
        let follow = prelude::ObjectBarFollow::new(anchor)
            .placement(prelude::ObjectBarPlacement::BottomLeft);
        let _bar = prelude::ObjectBar::empty()
            .follow_with(follow)
            .section([prelude::ObjectBarItem::badge("Path").filled(true)])
            .section_with(|g| {
                g.item(prelude::ObjectBarItem::icon_button("ok", "check"))
                    .item(prelude::ObjectBarItem::popover("pop", "anchor"))
            })
            .section_group(prelude::ObjectBarGroup::new().item(prelude::ObjectBarItem::text("px")));
        let insets = prelude::canvas_safe_insets(
            &prelude::Theme::duckx_light(),
            prelude::Density::Desktop,
            false,
            false,
            true,
            true,
        );
        assert_eq!(insets.top, px(48.0));
        let layout = prelude::compute_object_bar_follow_layout(
            anchor,
            size(px(200.0), px(32.0)),
            Bounds::new(point(px(62.0), px(48.0)), size(px(800.0), px(600.0))),
            prelude::ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(layout.placement, prelude::ObjectBarPlacement::BottomLeft);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_node_socket_stack_and_overlay() {
        use gpui::{Bounds, point, px, size};
        let bounds = Bounds::new(point(px(20.0), px(30.0)), size(px(140.0), px(160.0)));
        let sockets = vec![
            prelude::SocketDefUi::output("color", "Color", prelude::SocketTypeUi::Color)
                .connected(true),
            prelude::SocketDefUi::input("fill", "Fill", prelude::SocketTypeUi::Color)
                .connected(true),
        ];
        let _stack = prelude::SocketStack::output("test-out", sockets.clone());
        let _picker = prelude::SocketPicker::new("test-picker", sockets.clone());
        let _overlay =
            prelude::NodeSocketOverlay::from_bounds("test-overlay", bounds, sockets.clone());
        assert_eq!(prelude::chrome_layout::SOCKET_STACK_WIDTH, 11.0);
        assert!(
            prelude::socket_stack_bounds(bounds, prelude::SocketDirectionUi::Output, 1).is_some()
        );
        assert!(
            prelude::socket_wire_anchor_by_key(
                bounds,
                prelude::SocketDirectionUi::Output,
                &sockets,
                "color"
            )
            .is_some()
        );
    }

    #[test]
    fn prelude_exposes_checkbox_and_vector_input() {
        let _cb = prelude::Checkbox::new("cb", true)
            .indeterminate(false)
            .label("Enable");
        let axes = prelude::Theme::duckx_light().vector;
        let _vec = prelude::VectorInput::vec2("v2", [10.0, 20.0], 0.0..=100.0)
            .show_axis_colors(true)
            .linkable(true)
            .linked(true)
            .orientation(prelude::VectorOrientation::Horizontal);
        let _: prelude::VectorAxisColors = axes;
        assert_eq!(axes.take(2).len(), 2);
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_node_card_and_node_field() {
        let _card = prelude::NodeCard::new("ex", "Example")
            .flow_state(prelude::NodeFlowState::Idle)
            .child(prelude::NodeField::button("run", "Run"))
            .child(prelude::NodeField::int("count", 1, 0..=10))
            .child(
                prelude::NodeField::float("scale", 1.0, 0.0..=5.0)
                    .presentation(prelude::NodeFloatPresentation::SliderWithInput),
            )
            .child(prelude::NodeField::bool("on", true).checkbox())
            .child(prelude::NodeField::vec2(
                "offset",
                [0.0, 0.0],
                -100.0..=100.0,
            ))
            .child(prelude::NodeField::status(
                "st",
                prelude::NodeStatusKind::Info,
                "Ready",
            ))
            .child(prelude::NodeField::divider());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_new_document_modal_and_recent_entry() {
        let entry = prelude::RecentDocumentEntry::new(
            "C:/tmp/board.duckx",
            "board.duckx",
            "C:/tmp/board.duckx",
        )
        .missing(true)
        .badge("Recovery");
        assert!(entry.missing);
        assert_eq!(entry.badge.as_deref(), Some("Recovery"));
        let _modal = prelude::NewDocumentModal::new()
            .recent([entry.clone()])
            .backdrop(false);
        let _open_modal = prelude::OpenDocumentModal::new()
            .recent([entry.clone()])
            .backdrop(false);
        let _ws = prelude::CanvasWorkspace::new("Board").recent_files([entry]);
        assert!(!prelude::AppConfig::default().topbar_recent_enabled);
        assert_eq!(prelude::chrome_layout::TOPBAR_RECENT_FILE_COUNT, 6);
    }

    #[test]
    fn prelude_exposes_user_color_palette_and_builtin_guards() {
        let mut pal = prelude::UserColorPalette::default();
        let builtin = prelude::Color::hex(ACCENT_PALETTE[0]);
        assert!(prelude::is_builtin_palette_color(builtin));
        assert!(!pal.add_color(builtin));
        assert!(!pal.remove_color(builtin));

        let custom = prelude::Color::hex(0x1e293b);
        assert!(pal.add_color(custom));
        assert!(pal.remove_color(custom));
    }

    #[test]
    fn prelude_exposes_theme_overrides() {
        let base = prelude::Theme::duckx_dark();
        let mut edited = base.clone();
        edited.set_accent(prelude::Color::hex(0x56cfe1));
        let mut cache = prelude::ThemeOverrides::default();
        assert!(cache.update_from_diff("builtin:duckx-dark", &base, &edited));
        let diff = prelude::ThemeOverride::diff(&base, &edited);
        assert!(!diff.is_empty());
        assert_eq!(cache.apply_to("builtin:duckx-dark", &base), edited);
    }
}
