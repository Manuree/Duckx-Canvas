//! # gpui-duckx-desktop
//!
//! Desktop Canvas and Floating Island chrome and Node System UI components (`DESIGN.md` §9.2).
//! Depends only on `gpui-duckx-theme` and `gpui-duckx-primitives` (zero application-core coupling).

pub mod canvas;
pub mod context_menu;
pub mod modals;
pub mod node_card;
pub mod node_fields;
pub mod nodes;
pub mod object_bar;
pub mod selection;
pub mod theme_editor;
pub mod title_bar;
pub mod tool_dock;
pub mod workspace;

pub use canvas::{
    CanvasGrid, CanvasLabel, CanvasOutline, CanvasOutlinePoint, CanvasPointer, CanvasShape,
    CanvasStage, CanvasTextAlign, PointerButton, hit_test_shapes,
};
pub use context_menu::{ContextMenu, ContextMenuItem};
pub use modals::{
    AssetEntry, AssetsPanel, AssetsReopenButton, AssetsTab, FindModal, SettingsModal,
    SettingsModalProps, SettingsTab,
};
pub use node_card::{NodeCard, NodeFlowState};
pub use node_fields::{
    NodeBool, NodeBoolStyle, NodeButton, NodeColor, NodeCustom, NodeDisplay, NodeDivider,
    NodeDropdown, NodeField, NodeFieldLayout, NodeFileFilter, NodeFilePath, NodeFloat,
    NodeFloatPresentation, NodeInt, NodeItem, NodeMatrix, NodePreview, NodeProgress, NodeRange,
    NodeRow, NodeSection, NodeSegmented, NodeStatus, NodeStatusKind, NodeString, NodeVector,
    clamp_range_max, clamp_range_min,
};
pub use nodes::{
    DrivenBadge, NodeSocketOverlay, SocketDefUi, SocketDirectionUi, SocketPicker, SocketStack,
    SocketTypeUi, WirePreview, socket_stack_bounds, socket_stack_bounds_with_width,
    socket_stack_size, socket_stack_size_with_width, socket_wire_anchor, socket_wire_anchor_by_key,
    socket_wire_anchor_by_key_with_width, socket_wire_anchor_with_width, wire_bezier_controls,
    wire_bezier_point, wire_hit_test, wire_intersects_segment,
};
pub use object_bar::{ObjectBar, ObjectBarProps};
pub use selection::{
    CanvasHandle, HandleShape, ScaleHandle, SelectionHandle, SelectionMarquee, SelectionOverlay,
};
pub use theme_editor::{
    ThemeEditor, ThemeEditorEvent, ThemeEditorProps, ThemeEditorSection, ThemeEditorStatus,
    ThemeListItem,
};
pub use title_bar::WindowTitleBar;
pub use tool_dock::{ToolDock, ToolGroup, ToolItem};
pub use workspace::{CanvasGesture, CanvasSelection, CanvasWorkspace, GestureKeys};
