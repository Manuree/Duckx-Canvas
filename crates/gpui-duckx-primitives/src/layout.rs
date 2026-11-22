//! Flex layout helpers (`Row`, `Column`) and `Divider` (DESIGN.md §9.1).

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window, div, px,
};
use gpui_duckx_theme::{Density, FrameTier, Theme};

use crate::theme_ext::{resolve_theme, to_hsla};

/// Horizontal flex container with tier-driven gap and alignment.
#[derive(IntoElement)]
pub struct Row {
    gap_tier: Option<FrameTier>,
    align_center: bool,
    justify_between: bool,
    justify_center: bool,
    fill_w: bool,
    wrap: bool,
    theme: Option<Theme>,
    density: Option<Density>,
    children: Vec<AnyElement>,
}

impl Row {
    pub fn new() -> Self {
        Self {
            gap_tier: Some(FrameTier::Medium),
            align_center: true,
            justify_between: false,
            justify_center: false,
            fill_w: false,
            wrap: false,
            theme: None,
            density: None,
            children: Vec::new(),
        }
    }

    pub fn tier(mut self, tier: FrameTier) -> Self {
        self.gap_tier = Some(tier);
        self
    }

    pub fn gap_large(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Large);
        self
    }

    pub fn gap_medium(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Medium);
        self
    }

    pub fn gap_small(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Small);
        self
    }

    pub fn gap_none(mut self) -> Self {
        self.gap_tier = None;
        self
    }

    pub fn align_center(mut self, align: bool) -> Self {
        self.align_center = align;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.justify_between = true;
        self
    }

    pub fn justify_center(mut self) -> Self {
        self.justify_center = true;
        self
    }

    pub fn fill(mut self) -> Self {
        self.fill_w = true;
        self
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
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

impl Default for Row {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Row {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let gap = self.gap_tier.map_or(px(0.0), |t| px(theme.frame.gap(t)));
        let mut el: Div = div().flex().flex_row().gap(gap);
        if self.align_center {
            el = el.items_center();
        }
        if self.justify_between {
            el = el.justify_between();
        } else if self.justify_center {
            el = el.justify_center();
        }
        if self.fill_w {
            el = el.w_full();
        }
        if self.wrap {
            el = el.flex_wrap();
        }
        el.children(self.children)
    }
}

/// Vertical flex container with tier-driven gap and alignment.
#[derive(IntoElement)]
pub struct Column {
    gap_tier: Option<FrameTier>,
    align_center: bool,
    justify_between: bool,
    justify_center: bool,
    fill_w: bool,
    theme: Option<Theme>,
    density: Option<Density>,
    children: Vec<AnyElement>,
}

impl Column {
    pub fn new() -> Self {
        Self {
            gap_tier: Some(FrameTier::Medium),
            align_center: false,
            justify_between: false,
            justify_center: false,
            fill_w: false,
            theme: None,
            density: None,
            children: Vec::new(),
        }
    }

    pub fn tier(mut self, tier: FrameTier) -> Self {
        self.gap_tier = Some(tier);
        self
    }

    pub fn gap_large(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Large);
        self
    }

    pub fn gap_medium(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Medium);
        self
    }

    pub fn gap_small(mut self) -> Self {
        self.gap_tier = Some(FrameTier::Small);
        self
    }

    pub fn gap_none(mut self) -> Self {
        self.gap_tier = None;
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

    pub fn justify_center(mut self) -> Self {
        self.justify_center = true;
        self
    }

    pub fn fill(mut self) -> Self {
        self.fill_w = true;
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

impl Default for Column {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Column {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let gap = self.gap_tier.map_or(px(0.0), |t| px(theme.frame.gap(t)));
        let mut el: Div = div().flex().flex_col().gap(gap);
        if self.align_center {
            el = el.items_center();
        }
        if self.justify_between {
            el = el.justify_between();
        } else if self.justify_center {
            el = el.justify_center();
        }
        if self.fill_w {
            el = el.w_full();
        }
        el.children(self.children)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DividerOrientation {
    Horizontal,
    Vertical,
}

/// Hairline separator driven by `theme.border` (DESIGN.md §9.1).
#[derive(IntoElement)]
pub struct Divider {
    orientation: DividerOrientation,
    length: Option<Pixels>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Divider {
    pub fn horizontal() -> Self {
        Self {
            orientation: DividerOrientation::Horizontal,
            length: None,
            theme: None,
            density: None,
        }
    }

    pub fn vertical() -> Self {
        Self {
            orientation: DividerOrientation::Vertical,
            length: None,
            theme: None,
            density: None,
        }
    }

    pub fn length(mut self, len: Pixels) -> Self {
        self.length = Some(len);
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
}

impl RenderOnce for Divider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let color = to_hsla(theme.border);
        match self.orientation {
            DividerOrientation::Horizontal => {
                let d = div().h(px(1.0)).bg(color);
                match self.length {
                    Some(w) => d.w(w),
                    None => d.w_full(),
                }
            }
            DividerOrientation::Vertical => {
                let d = div().w(px(1.0)).bg(color);
                match self.length {
                    Some(h) => d.h(h),
                    None => d.h_full(),
                }
            }
        }
    }
}
