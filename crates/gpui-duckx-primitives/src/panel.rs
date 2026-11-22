//! Frame System surfaces (`Frame` and `Island`, DESIGN.md §3).
//!
//! Every container uses a [`FrameTier`]: radius, padding, and child gap are
//! derived strictly from `theme.frame`, never passed as ad-hoc numbers.

use gpui::{
    AnyElement, App, BoxShadow, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window,
    div, px,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme};

use crate::theme_ext::{elevation_shadows, resolve_theme, to_hsla, transparent_hsla};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    Panel,
    Floating,
    Modal,
    Toolbar,
    Snackbar,
    Field,
    Transparent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Column,
    Row,
}

/// Frame System surface container (`Large` / `Medium` / `Small`).
///
/// [`Island`] is a type alias for `Frame` with floating elevation convenience constructors.
#[derive(IntoElement)]
pub struct Frame {
    tier: FrameTier,
    surface: SurfaceKind,
    elevation: Option<Elevation>,
    visible: bool,
    bordered: bool,
    axis: Axis,
    wrap: bool,
    overflow_hidden: bool,
    flex_1: bool,
    min_w_0: bool,
    min_h_0: bool,
    align_center: bool,
    justify_between: bool,
    width: Option<Pixels>,
    height: Option<Pixels>,
    min_width: Option<Pixels>,
    max_width: Option<Pixels>,
    fill_w: bool,
    fill_h: bool,
    max_w_full: bool,
    max_h_full: bool,
    theme: Option<Theme>,
    density: Option<Density>,
    fill: Option<Color>,
    border_color: Option<Color>,
    shadows: Option<Vec<BoxShadow>>,
    children: Vec<AnyElement>,
}

pub type Island = Frame;

impl Frame {
    pub fn new(tier: FrameTier) -> Self {
        Self {
            tier,
            surface: match tier {
                FrameTier::Large => SurfaceKind::Panel,
                FrameTier::Medium | FrameTier::Small => SurfaceKind::Transparent,
            },
            elevation: None,
            visible: true,
            bordered: matches!(tier, FrameTier::Large),
            axis: Axis::Column,
            wrap: false,
            overflow_hidden: false,
            flex_1: false,
            min_w_0: false,
            min_h_0: false,
            align_center: false,
            justify_between: false,
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            fill_w: false,
            fill_h: false,
            max_w_full: false,
            max_h_full: false,
            theme: None,
            density: None,
            fill: None,
            border_color: None,
            shadows: None,
            children: Vec::new(),
        }
    }

    pub fn large() -> Self {
        Self::new(FrameTier::Large)
    }

    pub fn medium() -> Self {
        Self::new(FrameTier::Medium)
    }

    pub fn small() -> Self {
        Self::new(FrameTier::Small)
    }

    /// Floating island preset: Large tier with Floating surface and shadow.
    pub fn floating() -> Self {
        Self::large()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
    }

    /// Tool dock island preset: Large tier with Panel surface and Dock shadow.
    pub fn dock() -> Self {
        Self::large()
            .surface(SurfaceKind::Panel)
            .elevation(Elevation::Dock)
    }

    /// Modal island preset: Large tier with Modal surface and Modal shadow.
    pub fn modal() -> Self {
        Self::large()
            .surface(SurfaceKind::Modal)
            .elevation(Elevation::Modal)
    }

    pub fn surface(mut self, surface: SurfaceKind) -> Self {
        self.surface = surface;
        self
    }

    pub fn transparent(mut self) -> Self {
        self.surface = SurfaceKind::Transparent;
        self.bordered = false;
        self
    }

    pub fn elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = Some(elevation);
        self
    }

    /// Toggles surface fill/border visibility while preserving Frame spacing & radius.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    /// Paints this fill instead of the surface color.
    pub fn fill(mut self, color: Color) -> Self {
        self.fill = Some(color);
        self
    }

    /// Paints this border instead of the surface border.
    pub fn border_color(mut self, color: Color) -> Self {
        self.border_color = Some(color);
        self.bordered = true;
        self
    }

    /// Replaces elevation shadows. Used when the chrome shadow is not an elevation tier.
    pub fn shadows(mut self, shadows: Vec<BoxShadow>) -> Self {
        self.shadows = Some(shadows);
        self
    }

    pub fn row(mut self) -> Self {
        self.axis = Axis::Row;
        self
    }

    pub fn col(mut self) -> Self {
        self.axis = Axis::Column;
        self
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn overflow_hidden(mut self) -> Self {
        self.overflow_hidden = true;
        self
    }

    pub fn flex_1(mut self) -> Self {
        self.flex_1 = true;
        self
    }

    pub fn min_w_0(mut self) -> Self {
        self.min_w_0 = true;
        self
    }

    pub fn min_h_0(mut self) -> Self {
        self.min_h_0 = true;
        self
    }

    pub fn align_center(mut self) -> Self {
        self.align_center = true;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.justify_between = true;
        self
    }

    pub fn width(mut self, w: Pixels) -> Self {
        self.width = Some(w);
        self
    }

    pub fn height(mut self, h: Pixels) -> Self {
        self.height = Some(h);
        self
    }

    pub fn min_width(mut self, w: Pixels) -> Self {
        self.min_width = Some(w);
        self
    }

    pub fn max_width(mut self, w: Pixels) -> Self {
        self.max_width = Some(w);
        self
    }

    pub fn fill_width(mut self) -> Self {
        self.fill_w = true;
        self
    }

    pub fn fill_height(mut self) -> Self {
        self.fill_h = true;
        self
    }

    pub fn max_w_full(mut self) -> Self {
        self.max_w_full = true;
        self
    }

    pub fn max_h_full(mut self) -> Self {
        self.max_h_full = true;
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

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children<I>(mut self, children: impl IntoIterator<Item = I>) -> Self
    where
        I: IntoElement,
    {
        for c in children {
            self.children.push(c.into_any_element());
        }
        self
    }
}

impl RenderOnce for Frame {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let radius = px(theme.frame.radius(self.tier));
        let padding = px(theme.frame.padding(self.tier));
        let gap = px(theme.frame.gap(self.tier));

        let (mut bg, mut border) = if !self.visible || self.surface == SurfaceKind::Transparent {
            (transparent_hsla(), transparent_hsla())
        } else {
            match self.surface {
                SurfaceKind::Panel => (
                    to_hsla(theme.panel_surface_with_blur_fallback()),
                    to_hsla(theme.panel_border()),
                ),
                SurfaceKind::Floating => (
                    to_hsla(theme.floating_surface_with_blur_fallback()),
                    to_hsla(theme.floating_border()),
                ),
                SurfaceKind::Modal => (
                    to_hsla(theme.modal_surface()),
                    to_hsla(theme.modal_border()),
                ),
                SurfaceKind::Toolbar => (to_hsla(theme.toolbar_bg), to_hsla(theme.border)),
                SurfaceKind::Snackbar => {
                    (to_hsla(theme.snackbar_bg), to_hsla(theme.floating_border()))
                }
                SurfaceKind::Field => (to_hsla(theme.field.bg), to_hsla(theme.field.border)),
                SurfaceKind::Transparent => (transparent_hsla(), transparent_hsla()),
            }
        };
        if let Some(fill) = self.fill {
            bg = to_hsla(fill);
        }
        if let Some(color) = self.border_color {
            border = to_hsla(color);
        }
        let paint_fill =
            self.visible && (self.fill.is_some() || self.surface != SurfaceKind::Transparent);
        let paint_border = self.bordered
            && self.visible
            && (self.border_color.is_some() || self.surface != SurfaceKind::Transparent);

        let mut d = div().flex().rounded(radius).p(padding).gap(gap);

        d = match self.axis {
            Axis::Row => d.flex_row(),
            Axis::Column => d.flex_col(),
        };
        if self.wrap {
            d = d.flex_wrap();
        }
        if self.overflow_hidden {
            d = d.overflow_hidden();
        }
        if self.flex_1 {
            d = d.flex_1();
        }
        if self.min_w_0 {
            d = d.min_w_0();
        }
        if self.min_h_0 {
            d = d.min_h_0();
        }
        if self.align_center {
            d = d.items_center();
        }
        if self.justify_between {
            d = d.justify_between();
        }
        if paint_fill {
            d = d.bg(bg);
        }
        if paint_border {
            d = d.border_1().border_color(border);
        }
        if let Some(shadows) = self.shadows {
            if !shadows.is_empty() {
                d = d.shadow(shadows);
            }
        } else if let Some(elev) = self.elevation
            && self.visible
        {
            let shadows = elevation_shadows(&theme, elev);
            if !shadows.is_empty() {
                d = d.shadow(shadows);
            }
        }
        if let Some(w) = self.width {
            d = d.w(w);
        }
        if let Some(h) = self.height {
            d = d.h(h);
        }
        if let Some(mw) = self.min_width {
            d = d.min_w(mw);
        }
        if let Some(mw) = self.max_width {
            d = d.max_w(mw);
        }
        if self.fill_w {
            d = d.w_full();
        }
        if self.fill_h {
            d = d.h_full();
        }
        if self.max_w_full {
            d = d.max_w_full();
        }
        if self.max_h_full {
            d = d.max_h_full();
        }

        d.children(self.children)
    }
}
