//! Tabler-only Icon primitive (DESIGN.md §9.4, AGENTS.md rule 3).
//!
//! Icons are fetched into `assets/icons/tabler/` by `scripts/fetch-icons.ps1` and
//! never committed to the repository.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, ElementId, IntoElement, Pixels, RenderOnce, SharedString, Styled, TimedTransformation,
    Transformation, Window, div, px, svg,
};
use gpui_duckx_theme::{Color, Density, Theme};

use crate::theme_ext::{resolve_theme, to_hsla};

const TABLER_BASE: &str = "assets/icons/tabler";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconVariant {
    #[default]
    Outline,
    Filled,
}

impl IconVariant {
    pub fn as_dir(self) -> &'static str {
        match self {
            IconVariant::Outline => "outline",
            IconVariant::Filled => "filled",
        }
    }
}

/// Sizing mode for [`Icon`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum IconSize {
    /// Density default (`density.sizes().icon`).
    #[default]
    Auto,
    /// Fixed square size in logical pixels.
    Fixed(Pixels),
    /// Fill the parent container's content box on both axes (`size_full()`).
    /// Intended for square containers whose spacing is controlled by padding.
    Fill,
    /// Fill the parent container's inner height while preserving a 1:1 square aspect ratio
    /// (`h_full().aspect_square()`). Default for icon-only buttons (DESIGN.md §9.4).
    FillHeight,
    /// Fill the parent container's inner width while preserving a 1:1 square aspect ratio
    /// (`w_full().aspect_square()`).
    FillWidth,
}

/// A Tabler SVG icon loaded from `assets/icons/tabler/{outline,filled}/<name>.svg`.
#[derive(IntoElement)]
pub struct Icon {
    name: SharedString,
    variant: IconVariant,
    sizing: IconSize,
    color: Option<Color>,
    group_hover: Option<(SharedString, Color)>,
    group_active: Option<(ElementId, SharedString, Color)>,
    transformation: Option<TimedTransformation>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Icon {
    /// Default full-turn period for [`Icon::spin`].
    pub const DEFAULT_SPIN_PERIOD: Duration = Duration::from_millis(900);
    const SPIN_MAX_FPS: f32 = 60.0;

    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            variant: IconVariant::Outline,
            sizing: IconSize::Auto,
            color: None,
            group_hover: None,
            group_active: None,
            transformation: None,
            theme: None,
            density: None,
        }
    }

    pub fn variant(mut self, variant: IconVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn outline(self) -> Self {
        self.variant(IconVariant::Outline)
    }

    pub fn filled(self) -> Self {
        self.variant(IconVariant::Filled)
    }

    /// Sets an explicit square size in logical pixels (`IconSize::Fixed`).
    pub fn size(mut self, size: Pixels) -> Self {
        self.sizing = IconSize::Fixed(size);
        self
    }

    /// Sets the [`IconSize`] mode explicitly.
    pub fn sizing(mut self, sizing: IconSize) -> Self {
        self.sizing = sizing;
        self
    }

    /// Fills the parent container's content area on both axes (`IconSize::Fill`).
    pub fn fill(self) -> Self {
        self.sizing(IconSize::Fill)
    }

    /// Fills the parent container's inner height with a 1:1 aspect ratio (`IconSize::FillHeight`).
    pub fn fill_height(self) -> Self {
        self.sizing(IconSize::FillHeight)
    }

    /// Fills the parent container's inner width with a 1:1 aspect ratio (`IconSize::FillWidth`).
    pub fn fill_width(self) -> Self {
        self.sizing(IconSize::FillWidth)
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Overrides icon color when the named ancestor GPUI `.group(...)` is hovered.
    pub fn group_hover_color(mut self, group: impl Into<SharedString>, color: Color) -> Self {
        self.group_hover = Some((group.into(), color));
        self
    }

    /// Overrides icon color when the named ancestor GPUI `.group(...)` is pressed/active.
    pub fn group_active_color(
        mut self,
        id: impl Into<ElementId>,
        group: impl Into<SharedString>,
        color: Color,
    ) -> Self {
        self.group_active = Some((id.into(), group.into(), color));
        self
    }

    /// Applies a static [`Transformation`] to the underlying GPUI SVG element.
    /// Does not affect layout or hit testing.
    pub fn transformation(mut self, transformation: Transformation) -> Self {
        self.transformation = Some(transformation.into());
        self
    }

    /// Applies a scene-level periodic [`TimedTransformation`] to the underlying GPUI SVG element.
    /// GPUI clips and orders the animated SVG by its starting bounds, so keep motion within them.
    pub fn timed_transformation(mut self, transformation: TimedTransformation) -> Self {
        self.transformation = Some(transformation);
        self
    }

    /// Spins the icon clockwise in the scene using [`Self::DEFAULT_SPIN_PERIOD`]
    /// capped at 60 FPS when `spinning` is `true` (automatically paused under reduced motion).
    pub fn spin(self, spinning: bool) -> Self {
        if spinning {
            self.spin_period(Self::DEFAULT_SPIN_PERIOD)
        } else {
            self
        }
    }

    /// Spins the icon clockwise in the scene with a custom full-turn `period`,
    /// capped at 60 FPS (automatically paused under reduced motion).
    pub fn spin_period(self, period: Duration) -> Self {
        self.timed_transformation(
            TimedTransformation::rotation(period, Transformation::default())
                .with_max_fps(Self::SPIN_MAX_FPS),
        )
    }

    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(theme);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    pub fn asset_path(name: &str, variant: IconVariant) -> String {
        format!("{}/{}/{name}.svg", TABLER_BASE, variant.as_dir())
    }
}

impl RenderOnce for Icon {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let color = self.color.unwrap_or(theme.text.secondary);
        let path = Self::asset_path(self.name.as_ref(), self.variant);

        // GPUI logs `gpui::elements::svg: can't render at a zero size` when either
        // axis of the painted SVG is 0. A fixed size already known to be empty never
        // mounts the SVG. Fill modes keep a 1px floor so a crushed parent still paints.
        let fixed_size = match self.sizing {
            IconSize::Auto => Some(px(theme.control_sizes(density).icon)),
            IconSize::Fixed(size) => Some(size),
            IconSize::Fill | IconSize::FillHeight | IconSize::FillWidth => None,
        };
        if let Some(size) = fixed_size
            && size.as_f32() <= 0.0
        {
            return div().into_any_element();
        }

        let mut base = svg().path(path).flex_shrink_0().text_color(to_hsla(color));
        if let Some(transformation) = self.transformation {
            base = base.with_timed_transformation(transformation);
        }
        let mut base = match self.sizing {
            IconSize::Auto => base.size(fixed_size.unwrap_or(px(0.0))),
            IconSize::Fixed(size) => base.size(size),
            IconSize::Fill => base.size_full().min_w(px(1.0)).min_h(px(1.0)),
            IconSize::FillHeight => base.h_full().min_h(px(1.0)).min_w(px(1.0)).aspect_square(),
            IconSize::FillWidth => base.w_full().min_w(px(1.0)).min_h(px(1.0)).aspect_square(),
        };
        if let Some((group, hover_c)) = self.group_hover {
            base = base.group_hover(group, move |s| s.text_color(to_hsla(hover_c)));
        }
        if let Some((id, group, active_c)) = self.group_active {
            base.id(id)
                .group_active(group, move |s| s.text_color(to_hsla(active_c)))
                .into_any_element()
        } else {
            base.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_stores_static_and_timed_transformations() {
        let static_tf = Transformation::scale(gpui::size(0.9, 0.9));
        let icon = Icon::new("plug").transformation(static_tf);
        assert_eq!(icon.transformation, Some(static_tf.into()));

        let timed_tf = TimedTransformation::new(Duration::from_millis(600))
            .from(Transformation::scale(gpui::size(0.85, 0.85)))
            .to(Transformation::scale(gpui::size(1.0, 1.0)))
            .alternate();
        let animated = Icon::new("plug").timed_transformation(timed_tf);
        assert_eq!(animated.transformation, Some(timed_tf));
    }

    #[test]
    fn icon_spin_helpers_configure_rotation_transformation() {
        assert_eq!(Icon::new("loader").spin(false).transformation, None);

        let expected = TimedTransformation::rotation(
            Icon::DEFAULT_SPIN_PERIOD,
            Transformation::default(),
        )
        .with_max_fps(60.0);
        assert_eq!(
            Icon::new("loader").spin(true).transformation,
            Some(expected)
        );

        let custom_period = Duration::from_millis(1200);
        let expected_custom =
            TimedTransformation::rotation(custom_period, Transformation::default())
                .with_max_fps(60.0);
        assert_eq!(
            Icon::new("loader").spin_period(custom_period).transformation,
            Some(expected_custom)
        );
    }
}
