//! Frame System surfaces (`Frame` and `Island`, DESIGN.md §3).
//!
//! Every container uses a [`FrameTier`]: radius, padding, and child gap are
//! derived strictly from `theme.frame`, never passed as ad-hoc numbers.

use gpui::{
    AnyElement, App, BoxShadow, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme};

use crate::scroll_edge_fade::ScrollEdgeFade;
use crate::scrollbar::ScrollbarAxis;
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
    surface_explicit: bool,
    elevation: Option<Elevation>,
    elevation_explicit: bool,
    visible: bool,
    bordered: bool,
    bordered_explicit: bool,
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
    max_height: Option<Pixels>,
    scroll_axis: Option<ScrollbarAxis>,
    scroll_id: Option<SharedString>,
    scroll_handle: Option<ScrollHandle>,
    scroll_fade: bool,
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
            surface_explicit: false,
            elevation: None,
            elevation_explicit: false,
            visible: true,
            bordered: matches!(tier, FrameTier::Large),
            bordered_explicit: false,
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
            max_height: None,
            scroll_axis: None,
            scroll_id: None,
            scroll_handle: None,
            scroll_fade: true,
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
            .bordered(true)
    }

    /// Tool dock island preset: Large tier with Panel surface and Dock shadow.
    pub fn dock() -> Self {
        Self::large()
            .surface(SurfaceKind::Panel)
            .elevation(Elevation::Dock)
            .bordered(true)
    }

    /// Modal island preset: Large tier with Modal surface and Modal shadow.
    pub fn modal() -> Self {
        Self::large()
            .surface(SurfaceKind::Modal)
            .elevation(Elevation::Modal)
            .bordered(true)
    }

    pub fn surface(mut self, surface: SurfaceKind) -> Self {
        self.surface = surface;
        self.surface_explicit = true;
        self
    }

    pub fn transparent(mut self) -> Self {
        self.surface = SurfaceKind::Transparent;
        self.surface_explicit = true;
        self.bordered = false;
        self.bordered_explicit = true;
        self
    }

    pub fn elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = Some(elevation);
        self.elevation_explicit = true;
        self
    }

    /// Toggles surface fill/border visibility while preserving Frame spacing & radius.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self.bordered_explicit = true;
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
        self.bordered_explicit = true;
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

    pub fn max_height(mut self, h: Pixels) -> Self {
        self.max_height = Some(h);
        self
    }

    pub fn scroll_y(mut self, id: impl Into<SharedString>) -> Self {
        self.scroll_axis = Some(ScrollbarAxis::Vertical);
        self.scroll_id = Some(id.into());
        self
    }

    pub fn scroll_x(mut self, id: impl Into<SharedString>) -> Self {
        self.scroll_axis = Some(ScrollbarAxis::Horizontal);
        self.scroll_id = Some(id.into());
        self
    }

    pub fn scroll_both(mut self, id: impl Into<SharedString>) -> Self {
        self.scroll_axis = Some(ScrollbarAxis::Both);
        self.scroll_id = Some(id.into());
        self
    }

    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    pub fn scroll_fade(mut self, enabled: bool) -> Self {
        self.scroll_fade = enabled;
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn into_popover_frame(
        mut self,
        surface: Option<SurfaceKind>,
        elevation: Option<Elevation>,
        bordered: Option<bool>,
        axis: Option<Axis>,
        align_center: bool,
        justify_between: bool,
        width: Option<Pixels>,
        height: Option<Pixels>,
        min_width: Option<Pixels>,
        max_width: Option<Pixels>,
        theme: Theme,
        density: Density,
    ) -> Self {
        if let Some(s) = surface {
            self.surface = s;
            self.surface_explicit = true;
        } else if !self.surface_explicit {
            self.surface = SurfaceKind::Floating;
        }

        if let Some(e) = elevation {
            self.elevation = Some(e);
            self.elevation_explicit = true;
        } else if !self.elevation_explicit && self.surface != SurfaceKind::Transparent {
            self.elevation = Some(Elevation::Floating);
        }

        if let Some(b) = bordered {
            self.bordered = b;
            self.bordered_explicit = true;
        } else if !self.bordered_explicit {
            self.bordered = self.surface != SurfaceKind::Transparent;
        }

        if let Some(a) = axis {
            self.axis = a;
        }
        if align_center {
            self.align_center = true;
        }
        if justify_between {
            self.justify_between = true;
        }
        if let Some(w) = width {
            self.width = Some(w);
        }
        if let Some(h) = height {
            self.height = Some(h);
        }
        if let Some(mw) = min_width {
            self.min_width = Some(mw);
        }
        if let Some(mw) = max_width {
            self.max_width = Some(mw);
        }
        if self.theme.is_none() {
            self.theme = Some(theme);
        }
        if self.density.is_none() {
            self.density = Some(density);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn popover_debug_spec(
        &self,
    ) -> (FrameTier, SurfaceKind, Option<Elevation>, bool, Axis) {
        (
            self.tier,
            self.surface,
            self.elevation,
            self.bordered,
            self.axis,
        )
    }
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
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
        if let Some(mh) = self.max_height {
            d = d.max_h(mh);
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

        if let Some(axis) = self.scroll_axis {
            let sid = self
                .scroll_id
                .unwrap_or_else(|| SharedString::from("frame-scroll"));
            let handle = self.scroll_handle.unwrap_or_else(|| {
                let key = SharedString::from(format!("{sid}-scroll-handle"));
                window
                    .use_keyed_state(key, cx, |_, _| ScrollHandle::new())
                    .read(cx)
                    .clone()
            });
            let mut inner = div()
                .id(sid)
                .flex()
                .gap(gap)
                .w_full()
                .track_scroll(&handle)
                .on_scroll(|_, window, cx| {
                    cx.stop_propagation();
                    window.refresh();
                });
            inner = match self.axis {
                Axis::Row => inner.flex_row(),
                Axis::Column => inner.flex_col(),
            };
            if self.wrap {
                inner = inner.flex_wrap();
            }
            if self.align_center {
                inner = inner.items_center();
            }
            if self.justify_between {
                inner = inner.justify_between();
            }
            inner = match axis {
                ScrollbarAxis::Vertical => inner.overflow_y_scroll().min_h_0(),
                ScrollbarAxis::Horizontal => inner.overflow_x_scroll().min_w_0(),
                ScrollbarAxis::Both => inner.overflow_scroll().min_h_0().min_w_0(),
            };
            if self.fill_h || self.flex_1 {
                inner = inner.flex_1();
            }
            let mut wrap = div()
                .relative()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col();
            if self.fill_h || self.flex_1 {
                wrap = wrap.flex_1().min_h_0();
            }
            if self.min_w_0 {
                wrap = wrap.min_w_0();
            }
            if self.max_height.is_some() {
                wrap = wrap.min_h_0();
            }
            wrap = wrap.child(inner.children(self.children));
            if self.scroll_fade {
                let inner_tier = match self.tier {
                    FrameTier::Large => FrameTier::Medium,
                    FrameTier::Medium | FrameTier::Small => FrameTier::Small,
                };
                let mut fade = match axis {
                    ScrollbarAxis::Vertical => ScrollEdgeFade::vertical(&handle),
                    ScrollbarAxis::Horizontal => ScrollEdgeFade::horizontal(&handle),
                    ScrollbarAxis::Both => ScrollEdgeFade::both(&handle),
                }
                .surface(self.surface)
                .frame_tier(inner_tier)
                .theme(theme)
                .density(density);
                if let Some(fill) = self.fill {
                    fade = fade.color(fill);
                }
                wrap = wrap.child(fade);
            }
            return d.child(wrap);
        }

        d.children(self.children)
    }
}
