//! Tokenized text primitive (DESIGN.md §5, §9.1).

use gpui::prelude::*;
use gpui::{
    App, ElementId, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, px,
};
use gpui_duckx_theme::{Color, Density, MONO_FONT_FAMILY, TextSize, Theme, UI_FONT_FAMILY};

use crate::theme_ext::{resolve_theme, to_hsla};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TextTone {
    #[default]
    Primary,
    Secondary,
    Muted,
    Active,
    Custom(Color),
}

/// Text element sized and colored from [`Theme`] typography and text tokens.
#[derive(IntoElement)]
pub struct Text {
    content: SharedString,
    size: TextSize,
    weight: FontWeight,
    tone: TextTone,
    italic: bool,
    mono: bool,
    nowrap: bool,
    truncate: bool,
    group_hover: Option<(SharedString, Color)>,
    group_active: Option<(ElementId, SharedString, Color)>,
    font_family: Option<SharedString>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Text {
    pub fn new(content: impl Into<SharedString>) -> Self {
        Self {
            content: content.into(),
            size: TextSize::Base,
            weight: FontWeight::NORMAL,
            tone: TextTone::Primary,
            italic: false,
            mono: false,
            nowrap: false,
            truncate: false,
            group_hover: None,
            group_active: None,
            font_family: None,
            theme: None,
            density: None,
        }
    }

    pub fn size(mut self, size: TextSize) -> Self {
        self.size = size;
        self
    }

    pub fn xs(self) -> Self {
        self.size(TextSize::Xs)
    }

    pub fn sm(self) -> Self {
        self.size(TextSize::Sm)
    }

    pub fn md(self) -> Self {
        self.size(TextSize::Md)
    }

    pub fn base(self) -> Self {
        self.size(TextSize::Base)
    }

    pub fn lg(self) -> Self {
        self.size(TextSize::Lg)
    }

    pub fn xl(self) -> Self {
        self.size(TextSize::Xl)
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn medium(self) -> Self {
        self.weight(FontWeight::MEDIUM)
    }

    pub fn semibold(self) -> Self {
        self.weight(FontWeight::SEMIBOLD)
    }

    pub fn bold(self) -> Self {
        self.weight(FontWeight::BOLD)
    }

    pub fn tone(mut self, tone: TextTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn primary(self) -> Self {
        self.tone(TextTone::Primary)
    }

    pub fn secondary(self) -> Self {
        self.tone(TextTone::Secondary)
    }

    pub fn muted(self) -> Self {
        self.tone(TextTone::Muted)
    }

    pub fn active(self) -> Self {
        self.tone(TextTone::Active)
    }

    pub fn color(self, color: Color) -> Self {
        self.tone(TextTone::Custom(color))
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Draws the string in `family`. Missing glyphs stay with the platform fallback.
    pub fn font_family(mut self, family: impl Into<SharedString>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    pub fn nowrap(mut self) -> Self {
        self.nowrap = true;
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// Overrides text color when the named ancestor GPUI `.group(...)` is hovered.
    pub fn group_hover_color(mut self, group: impl Into<SharedString>, color: Color) -> Self {
        self.group_hover = Some((group.into(), color));
        self
    }

    /// Overrides text color when the named ancestor GPUI `.group(...)` is pressed/active.
    pub fn group_active_color(
        mut self,
        id: impl Into<ElementId>,
        group: impl Into<SharedString>,
        color: Color,
    ) -> Self {
        self.group_active = Some((id.into(), group.into(), color));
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

impl RenderOnce for Text {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, _) = resolve_theme(cx, self.theme, self.density);
        let color = match self.tone {
            TextTone::Primary => theme.text.primary,
            TextTone::Secondary => theme.text.secondary,
            TextTone::Muted => theme.text.muted,
            TextTone::Active => theme.text.active,
            TextTone::Custom(c) => c,
        };
        let font_size = px(theme.typography.size(self.size));

        let family = if let Some(family) = self.font_family {
            family
        } else if self.mono {
            MONO_FONT_FAMILY.into()
        } else {
            UI_FONT_FAMILY.into()
        };
        let mut d = div().font_family(family)
            .text_size(font_size)
            .font_weight(self.weight)
            .text_color(to_hsla(color));

        if self.italic {
            d = d.italic();
        }
        if self.nowrap {
            d = d.whitespace_nowrap();
        }
        if self.truncate {
            d = d.truncate();
        }
        if let Some((group, hover_c)) = self.group_hover {
            d = d.group_hover(group, move |s| s.text_color(to_hsla(hover_c)));
        }
        d = d.child(self.content);
        if let Some((id, group, active_c)) = self.group_active {
            d.id(id)
                .group_active(group, move |s| s.text_color(to_hsla(active_c)))
                .into_any_element()
        } else {
            d.into_any_element()
        }
    }
}
