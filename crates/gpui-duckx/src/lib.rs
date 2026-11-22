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
    ControlSizes, Density, Elevation, FrameRuleInputs, FrameSpec, FrameTier, FrameTokens,
    FrameViolation, GradientStop, LinearGradient, LoadWarning, MAX_GRADIENT_STOPS,
    MIN_GRADIENT_STOPS, MONO_FONT_FAMILY, NodeTokens, ShadowSpec, SocketColors, SocketStackTokens,
    TOKENS, TextSize, Theme, ThemeCatalog, ThemeEntry, ThemeLoad, ThemeSource, ThemeSwatches,
    TokenInfo, TokenKind, TokenValue, UI_FONT_FAMILY, VectorAxisColors, accent_palette,
    builtin_presets, load_theme_file, parse_theme, preset_gradients, save_theme_file,
    slugify_theme_name, to_json_string, token_info,
};

// Shared GPUI primitives (`gpui-duckx-primitives`)
pub use gpui_duckx_primitives::{
    Axis, Badge, Button, ButtonLayout, ButtonSize, ButtonVariant, Checkbox, ColorPicker, Column,
    Divider, DividerOrientation, Dropdown, DropdownItem, DropdownOption, FilesystemAssets,
    FillPreview, Frame, Icon, IconSize, IconVariant, InteractionState, Island, Modal, ModalDrag,
    ModalDragKind, ModalGeometry, NumberInput, PALETTE_NEUTRALS, PALETTE_PASTELS, PALETTE_VIVID,
    ProgressBar, Row, SegmentedControl, SegmentedOption, SegmentedOrientation, Slider, Snackbar,
    SnackbarKind, SurfaceKind, SwatchGrid, Switch, Text, TextInput, TextTone, ToggleButton,
    Tooltip, TooltipPlacement, TooltipView, UI_FONT_DIR, UiTheme, VectorInput, VectorOrientation,
    elevation_shadows, load_ui_fonts, paint_color_fill, paint_linear_gradient, resolve_theme,
    set_ui_theme, shadow_from_spec, to_hsla, to_rgba, ui_theme,
};

// Desktop Canvas & Floating Island chrome (`gpui-duckx-desktop`)
#[cfg(feature = "desktop")]
pub use gpui_duckx_desktop::{
    AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab, CanvasGesture, CanvasGrid,
    CanvasHandle, CanvasLabel, CanvasOutline, CanvasOutlinePoint, CanvasPointer, CanvasSelection,
    CanvasShape, CanvasStage, CanvasTextAlign, CanvasWorkspace, ContextMenu, ContextMenuItem,
    DrivenBadge, FindModal, GestureKeys, HandleShape, NodeBool, NodeBoolStyle, NodeButton,
    NodeCard, NodeColor, NodeCustom, NodeDisplay, NodeDivider, NodeDropdown, NodeField,
    NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat, NodeFloatPresentation, NodeFlowState,
    NodeInt, NodeItem, NodeMatrix, NodePreview, NodeProgress, NodeRange, NodeRow, NodeSection,
    NodeSegmented, NodeSocketOverlay, NodeStatus, NodeStatusKind, NodeString, NodeVector,
    ObjectBar, ObjectBarProps, PointerButton, ScaleHandle, SelectionHandle, SelectionMarquee,
    SelectionOverlay, SettingsModal, SettingsModalProps, SettingsTab, SocketDefUi,
    SocketDirectionUi, SocketPicker, SocketStack, SocketTypeUi, ThemeEditor, ThemeEditorEvent,
    ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus, ThemeListItem, ToolDock, ToolGroup,
    ToolItem, WindowTitleBar, WirePreview, clamp_range_max, clamp_range_min, hit_test_shapes,
    socket_stack_bounds, socket_stack_bounds_with_width, socket_stack_size,
    socket_stack_size_with_width, socket_wire_anchor, socket_wire_anchor_by_key,
    socket_wire_anchor_by_key_with_width, socket_wire_anchor_with_width, wire_bezier_controls,
    wire_bezier_point, wire_hit_test, wire_intersects_segment,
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
    set_ui_theme(cx, theme, density);
}

/// Convenient prelude for downstream applications (`use gpui_duckx::prelude::*;`).
pub mod prelude {
    pub use crate::{
        AppConfig, Appearance, Axis, Badge, Button, ButtonLayout, ButtonSize, ButtonVariant,
        Checkbox, Color, ColorFill, ColorPicker, Column, ControlSizes, Density, Divider,
        DividerOrientation, Dropdown, DropdownItem, DropdownOption, Elevation, FilesystemAssets,
        FillPreview, Frame, FrameRuleInputs, FrameSpec, FrameTier, FrameTokens, GradientStop, Icon,
        IconSize, IconVariant, InteractionState, Island, LinearGradient, MAX_GRADIENT_STOPS,
        MIN_GRADIENT_STOPS, MONO_FONT_FAMILY, Modal, ModalDrag, ModalDragKind, ModalGeometry,
        NodeTokens, NumberInput, ProgressBar, Row, SegmentedControl, SegmentedOption,
        SegmentedOrientation, Slider, Snackbar, SnackbarKind, SocketColors, SocketStackTokens,
        SurfaceKind, SwatchGrid, Switch, Text, TextInput, TextSize, TextTone, Theme, ThemeCatalog,
        ThemeEntry, ThemeSource, ThemeSwatches, ToggleButton, Tooltip, TooltipPlacement,
        TooltipView, UI_FONT_FAMILY, UiTheme, VectorAxisColors, VectorInput, VectorOrientation,
        builtin_presets, chrome_layout, elevation_shadows, load_ui_fonts, paint_color_fill,
        paint_linear_gradient, preset_gradients, resolve_theme, set_ui_theme, shadow_from_spec,
        to_hsla, to_rgba, ui_theme,
    };

    #[cfg(feature = "desktop")]
    pub use crate::{
        AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab, CanvasGesture, CanvasGrid,
        CanvasHandle, CanvasLabel, CanvasOutline, CanvasOutlinePoint, CanvasPointer,
        CanvasSelection, CanvasShape, CanvasStage, CanvasTextAlign, CanvasWorkspace, ContextMenu,
        ContextMenuItem, DrivenBadge, FindModal, GestureKeys, HandleShape, NodeBool, NodeBoolStyle,
        NodeButton, NodeCard, NodeColor, NodeCustom, NodeDisplay, NodeDivider, NodeDropdown,
        NodeField, NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat, NodeFloatPresentation,
        NodeFlowState, NodeInt, NodeItem, NodeMatrix, NodePreview, NodeProgress, NodeRange,
        NodeRow, NodeSection, NodeSegmented, NodeSocketOverlay, NodeStatus, NodeStatusKind,
        NodeString, NodeVector, ObjectBar, ObjectBarProps, PointerButton, ScaleHandle,
        SelectionHandle, SelectionMarquee, SelectionOverlay, SettingsModal, SettingsModalProps,
        SettingsTab, SocketDefUi, SocketDirectionUi, SocketPicker, SocketStack, SocketTypeUi,
        ThemeEditor, ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus,
        ThemeListItem, ToolDock, ToolGroup, ToolItem, WindowTitleBar, WirePreview, clamp_range_max,
        clamp_range_min, hit_test_shapes, socket_stack_bounds, socket_stack_bounds_with_width,
        socket_stack_size, socket_stack_size_with_width, socket_wire_anchor,
        socket_wire_anchor_by_key, socket_wire_anchor_by_key_with_width,
        socket_wire_anchor_with_width, wire_bezier_controls, wire_bezier_point, wire_hit_test,
        wire_intersects_segment,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_theme_and_chrome_layout() {
        let dark = Theme::duckx_dark();
        assert!(dark.frame.is_valid());
        let sizes = Density::Desktop.sizes();
        assert_eq!(sizes.button_sm, 22.0);
        assert_eq!(sizes.button_md, 28.0);
        assert_eq!(sizes.button_lg, 34.0);
        assert_eq!(sizes.icon_button, 34.0);
        assert_eq!(chrome_layout::title_bar_height(), 38.0);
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
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn prelude_exposes_canvas_handles_and_composable_object_bar() {
        let _sq = prelude::CanvasHandle::square();
        let _ci = prelude::CanvasHandle::circle();
        let _an = prelude::CanvasHandle::anchor(true).shape(prelude::HandleShape::Square);
        let _sel = prelude::SelectionHandle::Scale(prelude::ScaleHandle::NorthWest);
        let _bar = prelude::ObjectBar::empty();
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
}
