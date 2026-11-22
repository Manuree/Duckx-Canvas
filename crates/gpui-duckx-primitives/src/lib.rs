//! # gpui-duckx-primitives
//!
//! Shared GPUI widgets built strictly on `gpui-duckx-theme` tokens and the Frame System
//! (`Large` / `Medium` / `Small`). Contains zero application-core dependencies.

pub mod button;
pub mod color_picker;
pub mod dropdown;
pub mod feedback;
pub mod icon;
pub mod inputs;
pub mod layout;
pub mod panel;
pub mod text;
pub mod theme_ext;

pub use button::{Button, ButtonLayout, ButtonSize, ButtonVariant};
pub use color_picker::{
    ColorPicker, FillPreview, PALETTE_NEUTRALS, PALETTE_PASTELS, PALETTE_VIVID, SwatchGrid,
    paint_color_fill, paint_linear_gradient,
};
pub use dropdown::{Dropdown, DropdownItem, DropdownOption};
pub use feedback::{
    Badge, Modal, ModalDrag, ModalDragKind, ModalGeometry, ProgressBar, Snackbar, SnackbarKind,
    Tooltip, TooltipPlacement, TooltipView,
};
pub use icon::{Icon, IconSize, IconVariant};
pub use inputs::{
    Checkbox, NumberInput, SegmentedControl, SegmentedOption, SegmentedOrientation, Slider, Switch,
    TextInput, ToggleButton, VectorInput, VectorOrientation,
};
pub use layout::{Column, Divider, DividerOrientation, Row};
pub use panel::{Axis, Frame, Island, SurfaceKind};
pub use text::{Text, TextTone};
pub use theme_ext::{
    FilesystemAssets, InteractionState, UI_FONT_DIR, UiTheme, elevation_shadows, load_ui_fonts,
    resolve_theme, set_ui_theme, shadow_from_spec, to_hsla, to_rgba, ui_theme,
};
