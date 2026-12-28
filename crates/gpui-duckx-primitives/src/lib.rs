//! # gpui-duckx-primitives
//!
//! Shared GPUI widgets built strictly on `gpui-duckx-theme` tokens and the Frame System
//! (`Large` / `Medium` / `Small`). Contains zero application-core dependencies.

mod activatable_press;
pub mod button;
pub mod color_picker;
pub mod color_wheel;
pub mod combobox;
pub mod curve_editor;
pub mod dialog;
pub mod dropdown;
pub mod feedback;
pub mod icon;
pub mod inputs;
pub mod layout;
pub mod motion;
mod number_scrub;
pub mod panel;
pub mod popover;
mod screen_sample;
pub mod scroll_edge_fade;
pub mod scrollbar;
pub mod submenu;
pub mod text;
mod text_edit_line;
pub mod theme_ext;

pub use activatable_press::{
    begin_activatable_frame, outside_press_hits_activatable, should_consume_outside_press,
    stop_outside_press,
};
pub use button::{Button, ButtonLayout, ButtonSize, ButtonVariant};
pub use color_picker::{
    ActiveColorDrop, ColorPicker, FillPreview, PALETTE_NEUTRALS, PALETTE_PASTELS, PALETTE_VIVID,
    SwatchGrid, paint_color_fill, paint_conic_gradient, paint_diamond_gradient,
    paint_freeform_gradient, paint_linear_gradient, paint_radial_gradient,
};
pub use color_wheel::ColorWheel;
pub use combobox::{
    Combobox, ComboboxCancelCallback, ComboboxDynamicItemsCallback, ComboboxFavoriteCallback,
    ComboboxOpenCallback, ComboboxSelectCallback,
};
pub use curve_editor::{CurveEditor, CurveHistogram};
pub use dialog::{
    Dialog, DialogButton, DialogButtonRole, DialogFooterLayout, DialogIndexCallback,
    DialogKeyAction, DialogLevel, ModalBackdrop, cycle_focus, dialog_key_action,
    resolve_cancel_button, resolve_default_button,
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
pub use motion::{
    DEFAULT_SLIDE_DISTANCE_PX, PresencePhase, SlideDirection, SpringPreset, apply_motion_preference,
    ease_in_cubic, ease_in_out_cubic, ease_out_cubic, ease_out_quart, enter_animation,
    enter_slide_offset, exit_animation, motion_duration, step_presence_phase,
    sync_system_motion_preference, synced_loop_animation, system_prefers_reduced_motion,
    use_presence, with_enter_motion, with_exit_motion, with_presence_motion,
};
pub use panel::{Axis, Frame, Island, SurfaceKind};
pub use popover::{Popover, PopoverPlacement, compute_popover_origin};
pub use scroll_edge_fade::{
    ScrollEdgeFade, ScrollEdgeOpacity, is_translucent_color, is_translucent_surface,
    scroll_edge_fade_strengths, scroll_edge_item_opacity,
};
pub use scrollbar::{
    Scrollbar, ScrollbarAxis, ScrollbarThumbMetrics, ScrollbarVisibility, compute_scrollbar_thumb,
    scroll_offset_for_thumb_position,
};
pub use submenu::{
    Submenu, SubmenuAction, SubmenuChangeCallback, SubmenuCloseCallback, SubmenuItem,
    SubmenuSelectCallback,
};
pub use text::{Text, TextTone};
pub use theme_ext::{
    FilesystemAssets, InteractionState, MONO_FONT_DIR, UI_FONT_DIR, UiTheme, elevation_shadows,
    load_ui_fonts, resolve_theme, set_ui_theme, shadow_from_spec, to_hsla, to_rgba, ui_theme,
};
