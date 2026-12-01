//! Density profiles and control sizes (DESIGN.md §2, §4.2, §4.3).
//!
//! Components read sizes from the active [`Density`], never from literals.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Density {
    /// Pointer + keyboard (compact targets).
    #[default]
    Desktop,
    /// Tablet / mobile: 44px minimum hit targets.
    Touch,
}

impl Density {
    pub fn label(self) -> &'static str {
        match self {
            Density::Desktop => "Desktop",
            Density::Touch => "Touch",
        }
    }

    pub fn sizes(self) -> ControlSizes {
        match self {
            Density::Desktop => ControlSizes::DESKTOP,
            Density::Touch => ControlSizes::TOUCH,
        }
    }
}

/// Control geometry for one density profile, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlSizes {
    pub min_hit_target: f32,
    /// Small button height (`22px` Desktop / `32px` Touch).
    pub button_sm: f32,
    /// Medium button height (`28px` Desktop / `38px` Touch).
    pub button_md: f32,
    /// Large (default) button height (`34px` Desktop / `44px` Touch).
    pub button_lg: f32,
    /// Compact chip height (text `xs`).
    pub chip: f32,
    /// Pill button height (text `lg`).
    pub pill: f32,
    /// Icon square / toolbar button side.
    pub icon_button: f32,
    pub icon: f32,
    pub icon_small: f32,
    /// Compact chip/badge/driven/chevron/stepper/clear icon size.
    pub icon_xs: f32,
    /// Header / icon-browser preview icon size.
    pub icon_lg: f32,
    /// Header / title bar of objects; top bar / object bar height.
    pub bar: f32,
    pub tab_strip: f32,
    pub tab_indicator: f32,
    pub field_row: f32,
    /// Text input height.
    pub input: f32,
    pub slider_rail: f32,
    pub slider_thumb: f32,
    /// ColorPicker HSV/Alpha gradient bar height.
    pub color_rail: f32,
    pub switch_width: f32,
    pub switch_height: f32,
    /// Switch track inner padding.
    pub switch_inset: f32,
    pub scrollbar: f32,
    /// Horizontal text inset inside Large Small Frames with labels.
    pub inset_x: f32,
    /// Horizontal text inset inside Medium buttons.
    pub inset_x_medium: f32,
    /// Horizontal text inset inside compact/Small Small Frames (badges, inputs, list rows, etc.).
    pub inset_x_compact: f32,
    /// Uniform padding inside Large icon-only buttons (`IconSquare` / `Toolbar`).
    pub inset_icon: f32,
    /// Uniform padding inside Medium icon-only buttons.
    pub inset_icon_medium: f32,
    /// Uniform padding inside compact/Small icon-only buttons.
    pub inset_icon_compact: f32,
    pub swatch: f32,
    pub list_row: f32,
}

impl ControlSizes {
    pub const DESKTOP: ControlSizes = ControlSizes {
        min_hit_target: 22.0,
        button_sm: 22.0,
        button_md: 28.0,
        button_lg: 34.0,
        chip: 22.0,
        pill: 34.0,
        icon_button: 34.0,
        icon: 16.0,
        icon_small: 14.0,
        icon_xs: 12.0,
        icon_lg: 20.0,
        bar: 36.0,
        tab_strip: 34.0,
        tab_indicator: 2.0,
        field_row: 24.0,
        input: 30.0,
        slider_rail: 6.0,
        slider_thumb: 16.0,
        color_rail: 10.0,
        switch_width: 36.0,
        switch_height: 20.0,
        switch_inset: 2.0,
        scrollbar: 6.0,
        inset_x: 16.0,
        inset_x_medium: 12.0,
        inset_x_compact: 8.0,
        inset_icon: 8.0,
        inset_icon_medium: 6.0,
        inset_icon_compact: 4.0,
        swatch: 22.0,
        list_row: 34.0,
    };

    pub const TOUCH: ControlSizes = ControlSizes {
        min_hit_target: 44.0,
        button_sm: 32.0,
        button_md: 38.0,
        button_lg: 44.0,
        chip: 32.0,
        pill: 44.0,
        icon_button: 44.0,
        icon: 20.0,
        icon_small: 18.0,
        icon_xs: 14.0,
        icon_lg: 24.0,
        bar: 44.0,
        tab_strip: 44.0,
        tab_indicator: 3.0,
        field_row: 36.0,
        input: 44.0,
        slider_rail: 8.0,
        slider_thumb: 24.0,
        color_rail: 14.0,
        switch_width: 48.0,
        switch_height: 28.0,
        switch_inset: 3.0,
        scrollbar: 8.0,
        inset_x: 18.0,
        inset_x_medium: 15.0,
        inset_x_compact: 12.0,
        inset_icon: 10.0,
        inset_icon_medium: 8.0,
        inset_icon_compact: 6.0,
        swatch: 32.0,
        list_row: 44.0,
    };

    /// Returns a proportionally scaled copy of these control metrics (clamped to `0.1..=8.0`).
    pub fn scaled(self, scale: f32) -> Self {
        let s = if scale.is_finite() {
            scale.clamp(0.1, 8.0)
        } else {
            1.0
        };
        if (s - 1.0).abs() <= f32::EPSILON {
            return self;
        }
        Self {
            min_hit_target: self.min_hit_target * s,
            button_sm: self.button_sm * s,
            button_md: self.button_md * s,
            button_lg: self.button_lg * s,
            chip: self.chip * s,
            pill: self.pill * s,
            icon_button: self.icon_button * s,
            icon: self.icon * s,
            icon_small: self.icon_small * s,
            icon_xs: self.icon_xs * s,
            icon_lg: self.icon_lg * s,
            bar: self.bar * s,
            tab_strip: self.tab_strip * s,
            tab_indicator: (self.tab_indicator * s).max(1.0),
            field_row: self.field_row * s,
            input: self.input * s,
            slider_rail: (self.slider_rail * s).max(1.0),
            slider_thumb: self.slider_thumb * s,
            color_rail: (self.color_rail * s).max(1.0),
            switch_width: self.switch_width * s,
            switch_height: self.switch_height * s,
            switch_inset: self.switch_inset * s,
            scrollbar: (self.scrollbar * s).max(1.0),
            inset_x: self.inset_x * s,
            inset_x_medium: self.inset_x_medium * s,
            inset_x_compact: self.inset_x_compact * s,
            inset_icon: self.inset_icon * s,
            inset_icon_medium: self.inset_icon_medium * s,
            inset_icon_compact: self.inset_icon_compact * s,
            swatch: self.swatch * s,
            list_row: self.list_row * s,
        }
    }
}

/// Fixed chrome layout rules (DESIGN.md §2, §4.1).
pub mod layout {
    use super::Density;

    /// Island distance from the window edge.
    pub const CHROME_GAP: f32 = 10.0;
    pub const TITLE_BAR_ROW: f32 = 28.0;
    pub const CONTEXT_MENU_WIDTH: f32 = 180.0;
    pub const SUBMENU_WIDTH: f32 = 220.0;
    pub const SUBMENU_MAX_HEIGHT: f32 = 320.0;
    pub const MODAL_VIEWPORT_PADDING: f32 = 40.0;
    pub const MODAL_EDGE_GRIP: f32 = 6.0;
    pub const MODAL_TOP_EDGE_GRIP: f32 = 5.0;
    pub const MODAL_TOP_CORNER_GRIP: f32 = 8.0;
    pub const MODAL_CORNER_GRIP: f32 = 14.0;
    pub const CANVAS_BENTO_GAP: f32 = 16.0;
    pub const SELECTION_HANDLE: f32 = 10.0;
    pub const ROTATION_HANDLE_OFFSET: f32 = 22.0;
    pub const SOCKET_STACK_WIDTH: f32 = 11.0;
    pub const SOCKET_STACK_BORDER: f32 = 1.0;
    pub const SOCKET_STACK_SLOT_HEIGHT: f32 = SOCKET_STACK_WIDTH - 2.0 * SOCKET_STACK_BORDER;
    pub const FIND_MODAL: (f32, f32) = (360.0, 132.0);
    /// Width of an in-app message `Dialog` (clamped to the window by `max_w_full`).
    pub const DIALOG_WIDTH: f32 = 400.0;
    /// Right-edge Assets / Object Info column, including the chrome inset.
    pub const ASSETS_PANEL_WIDTH: f32 = 236.0;

    /// Inner slot height for a given outer stack width.
    pub fn socket_stack_slot_height(stack_width: f32) -> f32 {
        (stack_width - 2.0 * SOCKET_STACK_BORDER).max(1.0)
    }

    /// Total outer height of a connected [`SocketStack`] with `count` slots (`0.0` when hidden).
    pub const fn socket_stack_height(count: usize) -> f32 {
        if count == 0 {
            0.0
        } else {
            (count as f32) * SOCKET_STACK_SLOT_HEIGHT + 2.0 * SOCKET_STACK_BORDER
        }
    }

    /// Total outer height of a connected [`SocketStack`] with `count` slots for a dynamic `stack_width`.
    pub fn socket_stack_height_for_width(count: usize, stack_width: f32) -> f32 {
        if count == 0 {
            0.0
        } else {
            (count as f32) * socket_stack_slot_height(stack_width) + 2.0 * SOCKET_STACK_BORDER
        }
    }

    /// Max width of the centered document-name pill in the canvas title strip.
    pub const TITLE_PILL_MAX_WIDTH: f32 = 320.0;
    /// Max recent files shown in the top-bar quick-open strip.
    pub const TOPBAR_RECENT_FILE_COUNT: usize = 6;
    /// Default max pill width for a top-bar recent-file button (expands on hover).
    pub const TOPBAR_RECENT_FILE_MAX_WIDTH: f32 = 116.0;
    /// Expanded max pill width while hovering a top-bar recent-file button.
    pub const TOPBAR_RECENT_FILE_HOVER_MAX_WIDTH: f32 = 600.0;

    /// Total title bar height = row + 2 × chrome gap.
    pub const fn title_bar_height() -> f32 {
        TITLE_BAR_ROW + 2.0 * CHROME_GAP
    }

    /// Square side length for title-bar window controls and modal close buttons (`28px` Desktop, `44px` Touch).
    pub fn title_bar_button_size(density: Density) -> f32 {
        match density {
            Density::Desktop => TITLE_BAR_ROW,
            Density::Touch => density.sizes().bar,
        }
    }

    /// Border thickness of a bordered floating frame (`border_1()` = `1px` per side).
    const DOCK_BORDER: f32 = 1.0;

    /// Tool dock outer width = `2 × (large.padding + 1px border) + button`.
    ///
    /// Tool dock buttons sit directly inside the `Large` Frame (using `Medium` corner radius
    /// and zero-padding group columns), so inner content width equals `button` (`34px` Desktop
    /// / `44px` Touch) with symmetric `large.padding` on all four sides (`52px` Desktop / `62px` Touch).
    pub fn tool_dock_width(large_padding: f32, button: f32) -> f32 {
        2.0 * (large_padding + DOCK_BORDER) + button
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_width_matches_design() {
        assert_eq!(layout::tool_dock_width(8.0, 34.0), 52.0);
        assert_eq!(layout::tool_dock_width(8.0, 44.0), 62.0);
        assert_eq!(layout::title_bar_height(), 48.0);
        assert_eq!(layout::title_bar_button_size(Density::Desktop), 28.0);
        assert_eq!(
            layout::title_bar_button_size(Density::Desktop),
            ControlSizes::DESKTOP.button_md
        );
        assert_eq!(layout::title_bar_button_size(Density::Touch), 44.0);
        assert_eq!(
            layout::title_bar_button_size(Density::Touch),
            ControlSizes::TOUCH.button_lg
        );
        assert!(
            layout::title_bar_button_size(Density::Touch) >= ControlSizes::TOUCH.min_hit_target
        );
    }

    #[test]
    fn touch_meets_hit_target() {
        let t = ControlSizes::TOUCH;
        for v in [
            t.button_lg,
            t.pill,
            t.icon_button,
            t.input,
            t.list_row,
            t.tab_strip,
        ] {
            assert!(v >= t.min_hit_target);
        }
    }

    #[test]
    fn touch_scales_at_least_desktop() {
        let d = ControlSizes::DESKTOP;
        let t = ControlSizes::TOUCH;
        assert!(t.button_sm >= d.button_sm);
        assert!(t.button_md >= d.button_md);
        assert!(t.button_lg >= d.button_lg);
        assert!(t.icon_xs >= d.icon_xs);
        assert!(t.icon_lg >= d.icon_lg);
        assert!(t.inset_x_medium >= d.inset_x_medium);
        assert!(t.inset_x_compact >= d.inset_x_compact);
        assert!(t.inset_icon >= d.inset_icon);
        assert!(t.inset_icon_medium >= d.inset_icon_medium);
        assert!(t.inset_icon_compact >= d.inset_icon_compact);
        assert!(t.switch_inset >= d.switch_inset);
        assert!(t.color_rail >= d.color_rail);
    }

    #[test]
    fn button_size_tiers_align_across_controls() {
        for sizes in [ControlSizes::DESKTOP, ControlSizes::TOUCH] {
            assert!(sizes.button_sm < sizes.button_md);
            assert!(sizes.button_md < sizes.button_lg);
            assert_eq!(sizes.button_sm, sizes.chip);
            assert_eq!(sizes.button_lg, sizes.pill);
            assert_eq!(sizes.icon_button, sizes.button_lg);
            assert_eq!(sizes.list_row, sizes.button_lg);
            assert_eq!(sizes.tab_strip, sizes.button_lg);
        }
    }

    #[test]
    fn icon_only_button_inner_size() {
        let d = ControlSizes::DESKTOP;
        let t = ControlSizes::TOUCH;

        let desktop_lg = d.button_lg - 2.0 - 2.0 * d.inset_icon;
        let desktop_md = d.button_md - 2.0 - 2.0 * d.inset_icon_medium;
        let desktop_sm = d.button_sm - 2.0 - 2.0 * d.inset_icon_compact;
        let touch_lg = t.button_lg - 2.0 - 2.0 * t.inset_icon;
        let touch_md = t.button_md - 2.0 - 2.0 * t.inset_icon_medium;
        let touch_sm = t.button_sm - 2.0 - 2.0 * t.inset_icon_compact;

        assert_eq!(desktop_lg, 16.0);
        assert_eq!(desktop_lg, d.icon);
        assert_eq!(desktop_md, 14.0);
        assert_eq!(desktop_md, d.icon_small);
        assert_eq!(desktop_sm, 12.0);
        assert_eq!(desktop_sm, d.icon_xs);

        assert_eq!(touch_lg, 22.0);
        assert!(touch_lg >= t.icon);
        assert_eq!(touch_md, 20.0);
        assert_eq!(touch_md, t.icon);
        assert_eq!(touch_sm, 18.0);
        assert!(touch_sm < touch_md);
        assert!(touch_md < touch_lg);
        assert!(touch_sm >= t.icon_xs);
    }

    #[test]
    fn modal_grips_respect_bounds() {
        const {
            assert!(layout::MODAL_EDGE_GRIP > 0.0);
            assert!(layout::MODAL_TOP_EDGE_GRIP > 0.0);
            assert!(layout::MODAL_TOP_CORNER_GRIP > 0.0);
            assert!(layout::MODAL_CORNER_GRIP > 0.0);
            assert!(layout::MODAL_TOP_EDGE_GRIP <= layout::MODAL_EDGE_GRIP);
            assert!(layout::MODAL_TOP_CORNER_GRIP <= layout::MODAL_CORNER_GRIP);
            assert!(layout::SUBMENU_WIDTH > 0.0);
            assert!(layout::SUBMENU_MAX_HEIGHT > 0.0);
            assert!(layout::TOPBAR_RECENT_FILE_COUNT > 0);
            assert!(
                layout::TOPBAR_RECENT_FILE_HOVER_MAX_WIDTH > layout::TOPBAR_RECENT_FILE_MAX_WIDTH
            );
        }
    }

    #[test]
    fn socket_stack_layout_metrics() {
        assert_eq!(layout::SOCKET_STACK_WIDTH, 11.0);
        assert_eq!(layout::SOCKET_STACK_SLOT_HEIGHT, 9.0);
        assert_eq!(layout::socket_stack_height(0), 0.0);
        assert_eq!(layout::socket_stack_height(1), 11.0);
        assert_eq!(layout::socket_stack_height(2), 20.0);
        assert_eq!(layout::socket_stack_height(3), 29.0);
        assert_eq!(layout::socket_stack_slot_height(11.0), 9.0);
        assert_eq!(layout::socket_stack_slot_height(13.0), 11.0);
        assert_eq!(layout::socket_stack_height_for_width(0, 13.0), 0.0);
        assert_eq!(layout::socket_stack_height_for_width(1, 11.0), 11.0);
        assert_eq!(layout::socket_stack_height_for_width(2, 13.0), 24.0);
        assert_eq!(layout::socket_stack_height_for_width(3, 13.0), 35.0);
    }

    #[test]
    fn control_sizes_scaled_preserves_identity_and_scales_metrics() {
        let base = ControlSizes::DESKTOP;
        assert_eq!(base.scaled(1.0), base);
        let half = base.scaled(0.5);
        assert_eq!(half.button_sm, base.button_sm * 0.5);
        assert_eq!(half.icon, base.icon * 0.5);
        assert_eq!(half.tab_indicator, 1.0);
    }
}
