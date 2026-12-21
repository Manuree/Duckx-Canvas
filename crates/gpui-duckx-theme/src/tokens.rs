//! The [`Theme`] struct: every design token from DESIGN.md §3–§11.
//!
//! Each token has a stable dotted path (e.g. `button.hover_bg`) that is used by the
//! theme file format, the Storybook theme inspector, and fallback rules.

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::frame::{FrameRuleInputs, FrameSpec, FrameTier, FrameTokens};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

impl Appearance {
    pub fn label(self) -> &'static str {
        match self {
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    pub fn is_dark(self) -> bool {
        self == Appearance::Dark
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasColors {
    pub bg: Color,
    pub grid: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextColors {
    pub primary: Color,
    pub secondary: Color,
    pub muted: Color,
    pub active: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelTokens {
    pub bg: Color,
    pub opacity: f32,
    pub border: Color,
    pub border_opacity: f32,
    pub blur: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalTokens {
    pub bg: Color,
    pub opacity: f32,
    pub border: Color,
    pub border_opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatingTokens {
    pub opacity: f32,
    pub border: Color,
    pub border_opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldTokens {
    pub bg: Color,
    pub border: Color,
    pub hover_bg: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayTokens {
    pub color: Color,
    pub backdrop_opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonTokens {
    pub bg: Color,
    pub bg_opacity: f32,
    pub hover_bg: Color,
    pub hover_bg_opacity: f32,
    pub active_bg: Color,
    pub active_bg_opacity: f32,
    pub border_idle: Color,
    pub border_hover: Color,
    pub border_active: Color,
    pub idle_fg: Color,
    pub active_fg: Color,
    pub danger_fg: Color,
    pub danger_border_idle: Color,
    pub danger_hover_bg: Color,
    pub danger_border_hover: Color,
    pub danger_active_bg: Color,
    pub danger_hover_fg: Color,
    pub danger_active_fg: Color,
    pub shadow_opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderTokens {
    pub active_bg: Color,
    pub thumb_bg: Color,
    pub thumb_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarTokens {
    pub track: Color,
    pub thumb: Color,
    pub thumb_hover: Color,
}

/// Per-axis indicator bar colors for `VectorInput` (`vector.x` / `y` / `z` / `w`, DESIGN.md §6.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorAxisColors {
    pub x: Color,
    pub y: Color,
    pub z: Color,
    pub w: Color,
}

impl VectorAxisColors {
    /// Returns the theme color for axis index `0..4` (`X`, `Y`, `Z`, `W`), or `None` for `>= 4`.
    pub fn get(self, index: usize) -> Option<Color> {
        match index {
            0 => Some(self.x),
            1 => Some(self.y),
            2 => Some(self.z),
            3 => Some(self.w),
            _ => None,
        }
    }

    /// Returns all four axis colors `[x, y, z, w]`.
    pub fn as_array(self) -> [Color; 4] {
        [self.x, self.y, self.z, self.w]
    }

    /// Returns the first `count` axis colors (clamped to 4).
    pub fn take(self, count: usize) -> Vec<Color> {
        self.as_array().into_iter().take(count).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandleTokens {
    pub handle_color: Color,
    pub handle_border: Color,
    pub selection_width: f32,
}

/// Per-`SocketType` colors (DESIGN.md §6.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SocketColors {
    pub number: Color,
    pub text: Color,
    pub color: Color,
    pub image: Color,
    pub vec2: Color,
    pub bool: Color,
    pub path: Color,
    pub style: Color,
}

/// Appearance and geometry tokens for bounding-box [`SocketStack`]s (DESIGN.md §6.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SocketStackTokens {
    pub bg: Color,
    pub border: Color,
    pub active_border: Color,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeTokens {
    pub wire: Color,
    pub wire_opacity: f32,
    pub wire_preview: Color,
    pub wire_width: f32,
    pub driven_fg: Color,
    pub socket_stack: SocketStackTokens,
    pub socket: SocketColors,
}

/// Snackbar / feedback status colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusColors {
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub info: Color,
}

/// Elevation tiers (DESIGN.md §7). Alpha comes from `panel_shadow_opacity`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowTokens {
    pub dock_x: f32,
    pub dock_y: f32,
    pub dock_blur: f32,
    pub floating_x: f32,
    pub floating_y: f32,
    pub floating_blur: f32,
    pub modal_x: f32,
    pub modal_y: f32,
    pub modal_blur: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Elevation {
    Dock,
    Floating,
    Modal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub color: Color,
}

/// Type scale (DESIGN.md §5), logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typography {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub base: f32,
    pub lg: f32,
    pub xl: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextSize {
    Xs,
    Sm,
    Md,
    Base,
    Lg,
    Xl,
}

impl Typography {
    pub fn size(&self, s: TextSize) -> f32 {
        match s {
            TextSize::Xs => self.xs,
            TextSize::Sm => self.sm,
            TextSize::Md => self.md,
            TextSize::Base => self.base,
            TextSize::Lg => self.lg,
            TextSize::Xl => self.xl,
        }
    }
}

/// Named duration tier referencing [`Motion`] tokens (DESIGN.md §11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionDuration {
    Fast,
    #[default]
    Base,
    Slow,
}

impl MotionDuration {
    pub const ALL: [MotionDuration; 3] = [
        MotionDuration::Fast,
        MotionDuration::Base,
        MotionDuration::Slow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MotionDuration::Fast => "Fast",
            MotionDuration::Base => "Base",
            MotionDuration::Slow => "Slow",
        }
    }
}

/// Motion durations in milliseconds (DESIGN.md §11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub fast: f32,
    pub base: f32,
    pub slow: f32,
}

impl Motion {
    /// Returns the sanitized duration in milliseconds for `tier`, clamped to `0.0..=5000.0`.
    /// Non-finite values fall back to the default token duration (`120` / `180` / `240`).
    pub fn ms(self, tier: MotionDuration) -> f32 {
        let (raw, fallback) = match tier {
            MotionDuration::Fast => (self.fast, MOTION.fast),
            MotionDuration::Base => (self.base, MOTION.base),
            MotionDuration::Slow => (self.slow, MOTION.slow),
        };
        if raw.is_finite() {
            raw.clamp(0.0, 5000.0)
        } else {
            fallback
        }
    }

    /// Converts `tier` into a [`std::time::Duration`] (rounded to the nearest microsecond).
    pub fn duration(self, tier: MotionDuration) -> std::time::Duration {
        let micros = (f64::from(self.ms(tier)) * 1000.0).round() as u64;
        std::time::Duration::from_micros(micros)
    }

    pub fn fast_duration(self) -> std::time::Duration {
        self.duration(MotionDuration::Fast)
    }

    pub fn base_duration(self) -> std::time::Duration {
        self.duration(MotionDuration::Base)
    }

    pub fn slow_duration(self) -> std::time::Duration {
        self.duration(MotionDuration::Slow)
    }
}

/// Five canonical theme preview swatches (canvas, panel, text primary, text secondary, accent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeSwatches {
    pub canvas_bg: Color,
    pub panel_bg: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub accent: Color,
}

impl ThemeSwatches {
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            canvas_bg: theme.canvas.bg,
            panel_bg: theme.panel.bg,
            text_primary: theme.text.primary,
            text_secondary: theme.text.secondary,
            accent: theme.accent,
        }
    }

    pub fn as_array(self) -> [Color; 5] {
        [
            self.canvas_bg,
            self.panel_bg,
            self.text_primary,
            self.text_secondary,
            self.accent,
        ]
    }
}

/// The complete token set for one theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub appearance: Appearance,
    pub accent: Color,
    pub border: Color,
    pub canvas: CanvasColors,
    pub text: TextColors,
    pub panel: PanelTokens,
    pub panel_shadow_opacity: f32,
    pub modal: ModalTokens,
    pub toolbar_bg: Color,
    pub floating: FloatingTokens,
    pub field: FieldTokens,
    pub snackbar_bg: Color,
    pub overlay: OverlayTokens,
    pub titlebar_button_hover_bg: Color,
    pub button: ButtonTokens,
    pub slider: SliderTokens,
    pub switch_active_bg: Color,
    pub scrollbar: ScrollbarTokens,
    pub vector: VectorAxisColors,
    pub handle: HandleTokens,
    pub node: NodeTokens,
    pub status: StatusColors,
    pub shadow: ShadowTokens,
    pub frame: FrameTokens,
    pub typography: Typography,
    pub motion: Motion,
    /// Runtime UI scale multiplier (1.0 outside canvas-zoomed widgets). Not serialized.
    pub ui_scale: f32,
}

/// A token's value type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Color,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TokenValue {
    Color(Color),
    Number(f32),
}

impl TokenValue {
    pub fn kind(self) -> TokenKind {
        match self {
            TokenValue::Color(_) => TokenKind::Color,
            TokenValue::Number(_) => TokenKind::Number,
        }
    }

    pub fn as_color(self) -> Option<Color> {
        match self {
            TokenValue::Color(c) => Some(c),
            TokenValue::Number(_) => None,
        }
    }

    pub fn as_number(self) -> Option<f32> {
        match self {
            TokenValue::Number(n) => Some(n),
            TokenValue::Color(_) => None,
        }
    }
}

/// Static description of one token path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub path: &'static str,
    pub kind: TokenKind,
}

impl TokenInfo {
    /// Inspector group: the first path segment, or `core` for top-level tokens.
    pub fn group(&self) -> &'static str {
        match self.path.split_once('.') {
            Some((g, _)) => g,
            None => "core",
        }
    }

    /// Opacity-like numbers live in `0..=1`; everything else is pixels / ms.
    pub fn is_unit_interval(&self) -> bool {
        self.kind == TokenKind::Number && self.path.ends_with("opacity")
    }
}

macro_rules! token_table {
    ($( $path:literal => $kind:ident ( $($field:ident).+ ) ),* $(,)?) => {
        /// Every token path, in display / file order.
        pub const TOKENS: &[TokenInfo] = &[
            $( TokenInfo { path: $path, kind: TokenKind::$kind } ),*
        ];

        impl Theme {
            /// Reads a token by dotted path.
            pub fn get(&self, path: &str) -> Option<TokenValue> {
                match path {
                    $( $path => Some(TokenValue::$kind(self.$($field).+)), )*
                    _ => None,
                }
            }

            /// Writes a token by dotted path. Returns `false` for an unknown path or
            /// a value of the wrong kind.
            pub fn set(&mut self, path: &str, value: TokenValue) -> bool {
                match (path, value) {
                    $( ($path, TokenValue::$kind(v)) => { self.$($field).+ = v; true } )*
                    _ => false,
                }
            }
        }
    };
}

token_table! {
    "accent" => Color(accent),
    "border" => Color(border),
    "canvas.bg" => Color(canvas.bg),
    "canvas.grid" => Color(canvas.grid),
    "text.primary" => Color(text.primary),
    "text.secondary" => Color(text.secondary),
    "text.muted" => Color(text.muted),
    "text.active" => Color(text.active),
    "panel.bg" => Color(panel.bg),
    "panel.opacity" => Number(panel.opacity),
    "panel.border" => Color(panel.border),
    "panel.border_opacity" => Number(panel.border_opacity),
    "panel.blur" => Number(panel.blur),
    "panel_shadow_opacity" => Number(panel_shadow_opacity),
    "modal.bg" => Color(modal.bg),
    "modal.opacity" => Number(modal.opacity),
    "modal.border" => Color(modal.border),
    "modal.border_opacity" => Number(modal.border_opacity),
    "toolbar.bg" => Color(toolbar_bg),
    "floating.opacity" => Number(floating.opacity),
    "floating.border" => Color(floating.border),
    "floating.border_opacity" => Number(floating.border_opacity),
    "field.bg" => Color(field.bg),
    "field.border" => Color(field.border),
    "field.hover_bg" => Color(field.hover_bg),
    "snackbar.bg" => Color(snackbar_bg),
    "overlay.color" => Color(overlay.color),
    "overlay.backdrop_opacity" => Number(overlay.backdrop_opacity),
    "titlebar.button_hover_bg" => Color(titlebar_button_hover_bg),
    "button.bg" => Color(button.bg),
    "button.bg_opacity" => Number(button.bg_opacity),
    "button.hover_bg" => Color(button.hover_bg),
    "button.hover_bg_opacity" => Number(button.hover_bg_opacity),
    "button.active_bg" => Color(button.active_bg),
    "button.active_bg_opacity" => Number(button.active_bg_opacity),
    "button.border_idle" => Color(button.border_idle),
    "button.border_hover" => Color(button.border_hover),
    "button.border_active" => Color(button.border_active),
    "button.idle_fg" => Color(button.idle_fg),
    "button.active_fg" => Color(button.active_fg),
    "button.danger_fg" => Color(button.danger_fg),
    "button.danger_border_idle" => Color(button.danger_border_idle),
    "button.danger_hover_bg" => Color(button.danger_hover_bg),
    "button.danger_border_hover" => Color(button.danger_border_hover),
    "button.danger_active_bg" => Color(button.danger_active_bg),
    "button.danger_hover_fg" => Color(button.danger_hover_fg),
    "button.danger_active_fg" => Color(button.danger_active_fg),
    "button.shadow_opacity" => Number(button.shadow_opacity),
    "slider.active_bg" => Color(slider.active_bg),
    "slider.thumb_bg" => Color(slider.thumb_bg),
    "slider.thumb_radius" => Number(slider.thumb_radius),
    "switch.active_bg" => Color(switch_active_bg),
    "scrollbar.track" => Color(scrollbar.track),
    "scrollbar.thumb" => Color(scrollbar.thumb),
    "scrollbar.thumb_hover" => Color(scrollbar.thumb_hover),
    "vector.x" => Color(vector.x),
    "vector.y" => Color(vector.y),
    "vector.z" => Color(vector.z),
    "vector.w" => Color(vector.w),
    "handle.handle_color" => Color(handle.handle_color),
    "handle.handle_border" => Color(handle.handle_border),
    "handle.selection_width" => Number(handle.selection_width),
    "node.wire" => Color(node.wire),
    "node.wire_opacity" => Number(node.wire_opacity),
    "node.wire_preview" => Color(node.wire_preview),
    "node.wire_width" => Number(node.wire_width),
    "node.driven_fg" => Color(node.driven_fg),
    "node.socket_stack.bg" => Color(node.socket_stack.bg),
    "node.socket_stack.border" => Color(node.socket_stack.border),
    "node.socket_stack.active_border" => Color(node.socket_stack.active_border),
    "node.socket_stack.width" => Number(node.socket_stack.width),
    "node.socket.number" => Color(node.socket.number),
    "node.socket.text" => Color(node.socket.text),
    "node.socket.color" => Color(node.socket.color),
    "node.socket.image" => Color(node.socket.image),
    "node.socket.vec2" => Color(node.socket.vec2),
    "node.socket.bool" => Color(node.socket.bool),
    "node.socket.path" => Color(node.socket.path),
    "node.socket.style" => Color(node.socket.style),
    "status.success" => Color(status.success),
    "status.warning" => Color(status.warning),
    "status.error" => Color(status.error),
    "status.info" => Color(status.info),
    "shadow.dock_x" => Number(shadow.dock_x),
    "shadow.dock_y" => Number(shadow.dock_y),
    "shadow.dock_blur" => Number(shadow.dock_blur),
    "shadow.floating_x" => Number(shadow.floating_x),
    "shadow.floating_y" => Number(shadow.floating_y),
    "shadow.floating_blur" => Number(shadow.floating_blur),
    "shadow.modal_x" => Number(shadow.modal_x),
    "shadow.modal_y" => Number(shadow.modal_y),
    "shadow.modal_blur" => Number(shadow.modal_blur),
    "frame.large.radius" => Number(frame.large.radius),
    "frame.large.padding" => Number(frame.large.padding),
    "frame.medium.radius" => Number(frame.medium.radius),
    "frame.medium.padding" => Number(frame.medium.padding),
    "frame.small.radius" => Number(frame.small.radius),
    "frame.small.padding" => Number(frame.small.padding),
    "frame.radius_min" => Number(frame.radius_min),
    "typography.xs" => Number(typography.xs),
    "typography.sm" => Number(typography.sm),
    "typography.md" => Number(typography.md),
    "typography.base" => Number(typography.base),
    "typography.lg" => Number(typography.lg),
    "typography.xl" => Number(typography.xl),
    "motion.fast" => Number(motion.fast),
    "motion.base" => Number(motion.base),
    "motion.slow" => Number(motion.slow),
}

pub fn token_info(path: &str) -> Option<TokenInfo> {
    TOKENS.iter().copied().find(|t| t.path == path)
}

const fn c(hex: u32) -> Color {
    Color::hex(hex)
}

const ACCENT_SOCKETS: SocketColors = SocketColors {
    number: c(0x56cfe1),
    text: c(0xffbf69),
    color: c(0xff7f6e),
    image: c(0xc77dff),
    vec2: c(0x5a67d8),
    bool: c(0xb8de6f),
    path: c(0x5dd39e),
    style: c(0xff9f43),
};

const LIGHT_STATUS: StatusColors = StatusColors {
    success: c(0x0e6f45),
    warning: c(0x935000),
    error: c(0xbe122a),
    info: c(0x07677d),
};

const DARK_STATUS: StatusColors = StatusColors {
    success: c(0x5dd39e),
    warning: c(0xffbf69),
    error: c(0xf86b77),
    info: c(0x56cfe1),
};

const LIGHT_VECTOR_AXES: VectorAxisColors = VectorAxisColors {
    x: c(0xf38ba8),
    y: c(0xa6e3a1),
    z: c(0x89b4fa),
    w: c(0xcba6f7),
};

const DARK_VECTOR_AXES: VectorAxisColors = VectorAxisColors {
    x: c(0xf86b77),
    y: c(0x5dd39e),
    z: c(0x5ea3f8),
    w: c(0xc77dff),
};

const TYPOGRAPHY: Typography = Typography {
    xs: 11.0,
    sm: 11.0,
    md: 12.0,
    base: 13.0,
    lg: 14.0,
    xl: 18.0,
};

const MOTION: Motion = Motion {
    fast: 120.0,
    base: 180.0,
    slow: 240.0,
};

impl Theme {
    /// Base token set for an appearance (= Duckx Light / Duckx Dark).
    /// Theme files are applied on top of this; missing keys keep these values.
    pub fn base(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::duckx_light(),
            Appearance::Dark => Self::duckx_dark(),
        }
    }

    /// Structural light fallback used when user JSON omits keys (`Theme::base(Appearance::Light)`).
    /// Values for the built-in `Duckx Light` preset itself live in `assets/themes/duckx-light.json`.
    pub fn duckx_light() -> Self {
        let accent = c(0xf7995e);
        Self {
            name: "Duckx Light".into(),
            appearance: Appearance::Light,
            accent,
            border: c(0xdcdce5),
            canvas: CanvasColors {
                bg: c(0xf2f2f7),
                grid: c(0xd6d6df),
            },
            text: TextColors {
                primary: c(0x575964),
                secondary: c(0x888b97),
                muted: c(0xbcbec5),
                active: accent,
            },
            panel: PanelTokens {
                bg: c(0xffffff),
                opacity: 0.95,
                border: c(0xdcdce5),
                border_opacity: 1.0,
                blur: 20.0,
            },
            panel_shadow_opacity: 0.1,
            modal: ModalTokens {
                bg: c(0xffffff),
                opacity: 1.0,
                border: c(0xdcdce5),
                border_opacity: 1.0,
            },
            toolbar_bg: c(0xffffff),
            floating: FloatingTokens {
                opacity: 1.0,
                border: c(0xdcdce5),
                border_opacity: 1.0,
            },
            field: FieldTokens {
                bg: c(0xefeff5),
                border: c(0xd4d4df),
                hover_bg: c(0xe4e4ee),
            },
            snackbar_bg: c(0xffffff),
            overlay: OverlayTokens {
                color: c(0x181a24),
                backdrop_opacity: 0.24,
            },
            titlebar_button_hover_bg: c(0xe4e4ee),
            button: ButtonTokens {
                bg: c(0xffffff),
                bg_opacity: 1.0,
                hover_bg: c(0x656874),
                hover_bg_opacity: 0.05,
                active_bg: c(0xffebd8),
                active_bg_opacity: 1.0,
                border_idle: c(0xf2f2f7),
                border_hover: c(0xd0d0dd),
                border_active: c(0xf5c8a4),
                idle_fg: c(0x656874),
                active_fg: c(0x50525c),
                danger_fg: c(0xc81e34),
                danger_border_idle: c(0xe4a1ac),
                danger_hover_bg: c(0xd91a34),
                danger_border_hover: c(0xd91a34),
                danger_active_bg: c(0xb8142a),
                danger_hover_fg: c(0xffffff),
                danger_active_fg: c(0xffffff),
                shadow_opacity: 0.08,
            },
            slider: SliderTokens {
                active_bg: accent,
                thumb_bg: c(0xffffff),
                thumb_radius: 999.0,
            },
            switch_active_bg: accent,
            scrollbar: ScrollbarTokens {
                track: c(0xefeff5),
                thumb: c(0x858997),
                thumb_hover: c(0x656874),
            },
            vector: LIGHT_VECTOR_AXES,
            handle: HandleTokens {
                handle_color: accent,
                handle_border: c(0xffffff),
                selection_width: 1.0,
            },
            node: NodeTokens {
                wire: accent,
                wire_opacity: 0.9,
                wire_preview: accent,
                wire_width: 1.5,
                driven_fg: c(0x3d49b8),
                socket_stack: SocketStackTokens {
                    bg: c(0xffffff),
                    border: c(0xdcdce5),
                    active_border: c(0xffffff),
                    width: crate::scale::layout::SOCKET_STACK_WIDTH,
                },
                socket: ACCENT_SOCKETS,
            },
            status: LIGHT_STATUS,
            shadow: ShadowTokens {
                dock_x: 2.0,
                dock_y: 0.0,
                dock_blur: 12.0,
                floating_x: 0.0,
                floating_y: 10.0,
                floating_blur: 30.0,
                modal_x: 0.0,
                modal_y: 16.0,
                modal_blur: 48.0,
            },
            frame: FrameTokens::default(),
            typography: TYPOGRAPHY,
            motion: MOTION,
            ui_scale: 1.0,
        }
    }

    /// Structural dark fallback used when user JSON omits keys (`Theme::base(Appearance::Dark)`).
    /// Values for the built-in `Duckx Dark` preset itself live in `assets/themes/duckx-dark.json`.
    pub fn duckx_dark() -> Self {
        let accent = c(0xf7995e);
        Self {
            name: "Duckx Dark".into(),
            appearance: Appearance::Dark,
            accent,
            border: c(0x2f2f43),
            canvas: CanvasColors {
                bg: c(0x14141d),
                grid: c(0x252536),
            },
            text: TextColors {
                primary: c(0xe4e5ec),
                secondary: c(0xaeb4c6),
                muted: c(0x898fa6),
                active: accent,
            },
            panel: PanelTokens {
                bg: c(0x1c1c29),
                opacity: 0.9,
                border: c(0x2f2f43),
                border_opacity: 1.0,
                blur: 14.0,
            },
            panel_shadow_opacity: 0.35,
            modal: ModalTokens {
                bg: c(0x1f1f2e),
                opacity: 1.0,
                border: c(0x2f2f43),
                border_opacity: 1.0,
            },
            toolbar_bg: c(0x1c1c29),
            floating: FloatingTokens {
                opacity: 1.0,
                border: c(0x2f2f43),
                border_opacity: 1.0,
            },
            field: FieldTokens {
                bg: c(0x13131c),
                border: c(0x2c2c40),
                hover_bg: c(0x4a4d69),
            },
            snackbar_bg: c(0x232334),
            overlay: OverlayTokens {
                color: c(0x05050a),
                backdrop_opacity: 0.5,
            },
            titlebar_button_hover_bg: c(0x2f2f43),
            button: ButtonTokens {
                bg: c(0x262638),
                bg_opacity: 0.0,
                hover_bg: c(0xffffff),
                hover_bg_opacity: 0.08,
                active_bg: accent,
                active_bg_opacity: 0.12,
                border_idle: c(0x28283b),
                border_hover: c(0x3e3e57),
                border_active: c(0x5e3c2c),
                idle_fg: c(0xaeb4c6),
                active_fg: c(0xe4e5ec),
                danger_fg: c(0xf27885),
                danger_border_idle: c(0x632c37),
                danger_hover_bg: c(0xd91f35),
                danger_border_hover: c(0xd91f35),
                danger_active_bg: c(0xb8172b),
                danger_hover_fg: c(0xffffff),
                danger_active_fg: c(0xffffff),
                shadow_opacity: 0.15,
            },
            slider: SliderTokens {
                active_bg: accent,
                thumb_bg: c(0xffffff),
                thumb_radius: 999.0,
            },
            switch_active_bg: accent,
            scrollbar: ScrollbarTokens {
                track: c(0x13131c),
                thumb: c(0x5f6480),
                thumb_hover: c(0x797f9c),
            },
            vector: DARK_VECTOR_AXES,
            handle: HandleTokens {
                handle_color: accent,
                handle_border: c(0x14141d),
                selection_width: 1.0,
            },
            node: NodeTokens {
                wire: accent,
                wire_opacity: 0.9,
                wire_preview: accent,
                wire_width: 1.5,
                driven_fg: c(0x89b4fa),
                socket_stack: SocketStackTokens {
                    bg: c(0x1c1c29),
                    border: c(0x2f2f43),
                    active_border: c(0x14141d),
                    width: crate::scale::layout::SOCKET_STACK_WIDTH,
                },
                socket: ACCENT_SOCKETS,
            },
            status: DARK_STATUS,
            shadow: ShadowTokens {
                dock_x: 2.0,
                dock_y: 0.0,
                dock_blur: 12.0,
                floating_x: 0.0,
                floating_y: 12.0,
                floating_blur: 34.0,
                modal_x: 0.0,
                modal_y: 16.0,
                modal_blur: 50.0,
            },
            frame: FrameTokens::default(),
            typography: TYPOGRAPHY,
            motion: MOTION,
            ui_scale: 1.0,
        }
    }

    /// Returns control geometry scaled by [`Self::ui_scale`] for the requested [`Density`].
    pub fn control_sizes(&self, density: crate::scale::Density) -> crate::scale::ControlSizes {
        density.sizes().scaled(self.ui_scale)
    }

    /// Returns a proportionally scaled theme copy (used for canvas-zoomed nodes) while preserving Nested Curves.
    pub fn scaled(&self, scale: f32) -> Self {
        let s = if scale.is_finite() {
            scale.clamp(0.1, 8.0)
        } else {
            1.0
        };
        if (s - 1.0).abs() <= f32::EPSILON {
            return self.clone();
        }
        let mut out = self.clone();
        out.ui_scale *= s;
        out.typography = Typography {
            xs: self.typography.xs * s,
            sm: self.typography.sm * s,
            md: self.typography.md * s,
            base: self.typography.base * s,
            lg: self.typography.lg * s,
            xl: self.typography.xl * s,
        };
        out.frame = FrameTokens {
            large: crate::frame::FrameSpec {
                radius: self.frame.large.radius * s,
                padding: self.frame.large.padding * s,
            },
            medium: crate::frame::FrameSpec {
                radius: self.frame.medium.radius * s,
                padding: self.frame.medium.padding * s,
            },
            small: crate::frame::FrameSpec {
                radius: self.frame.small.radius * s,
                padding: self.frame.small.padding * s,
            },
            radius_min: self.frame.radius_min * s,
        };
        out.slider.thumb_radius = self.slider.thumb_radius * s;
        out.node.wire_width = self.node.wire_width * s;
        out.node.socket_stack.width = (self.node.socket_stack.width * s).max(3.0);
        out.shadow.dock_x = self.shadow.dock_x * s;
        out.shadow.dock_y = self.shadow.dock_y * s;
        out.shadow.dock_blur = self.shadow.dock_blur * s;
        out.shadow.floating_x = self.shadow.floating_x * s;
        out.shadow.floating_y = self.shadow.floating_y * s;
        out.shadow.floating_blur = self.shadow.floating_blur * s;
        out
    }

    // ---- Derived values (DESIGN.md §6.6). Components use these, not raw tokens. ----

    /// Panel surface = `panel.bg` × `panel.opacity`.
    pub fn panel_surface(&self) -> Color {
        self.panel.bg.opacity(self.panel.opacity)
    }

    /// Translucent surface fallback for `panel.blur` until real glass backdrop blur
    /// over the canvas lands with `duckx-render` / GPUI support (ROADMAP Phase 1.1).
    pub fn panel_surface_with_blur_fallback(&self) -> Color {
        self.surface_with_blur_fallback(self.panel.opacity)
    }

    /// Floating surface = `panel.bg` × `floating.opacity`, with the same translucent
    /// blur fallback when `floating.opacity < 1.0`.
    pub fn floating_surface_with_blur_fallback(&self) -> Color {
        self.surface_with_blur_fallback(self.floating.opacity)
    }

    fn surface_with_blur_fallback(&self, opacity: f32) -> Color {
        if self.panel.blur <= 0.0 || opacity >= 0.999 {
            return self.panel.bg.opacity(opacity);
        }
        let t = (self.panel.blur / 40.0).clamp(0.0, 1.0);
        let alpha = (opacity + (1.0 - opacity) * 0.25 * t).clamp(0.0, 1.0);
        let tint = if self.appearance.is_dark() {
            self.panel.bg.mix(self.panel.border, 0.14 * t)
        } else {
            self.panel.bg.mix(Color::WHITE, 0.18 * t)
        };
        tint.with_alpha(alpha)
    }

    pub fn panel_border(&self) -> Color {
        self.panel.border.opacity(self.panel.border_opacity)
    }

    pub fn modal_surface(&self) -> Color {
        self.modal.bg.opacity(self.modal.opacity)
    }

    pub fn modal_border(&self) -> Color {
        self.modal.border.opacity(self.modal.border_opacity)
    }

    /// Floating islands (object bar, menus, popovers) use the panel bg at `floating.opacity`.
    pub fn floating_surface(&self) -> Color {
        self.panel.bg.opacity(self.floating.opacity)
    }

    pub fn floating_border(&self) -> Color {
        self.floating.border.opacity(self.floating.border_opacity)
    }

    pub fn backdrop(&self) -> Color {
        self.overlay.color.opacity(self.overlay.backdrop_opacity)
    }

    pub fn button_bg(&self) -> Color {
        self.button.bg.opacity(self.button.bg_opacity)
    }

    pub fn button_hover_bg(&self) -> Color {
        self.button.hover_bg.opacity(self.button.hover_bg_opacity)
    }

    pub fn button_active_bg(&self) -> Color {
        self.button.active_bg.opacity(self.button.active_bg_opacity)
    }

    pub fn wire(&self) -> Color {
        self.node.wire.opacity(self.node.wire_opacity)
    }

    pub fn swatches(&self) -> ThemeSwatches {
        ThemeSwatches::from_theme(self)
    }

    /// Applies Global Frame System rule inputs and re-derives Medium/Large radii.
    pub fn set_frame_rules(&mut self, rules: FrameRuleInputs) {
        self.frame.set_rules(rules);
    }

    pub fn shadow(&self, elevation: Elevation) -> ShadowSpec {
        let s = &self.shadow;
        let (x, y, blur) = match elevation {
            Elevation::Dock => (s.dock_x, s.dock_y, s.dock_blur),
            Elevation::Floating => (s.floating_x, s.floating_y, s.floating_blur),
            Elevation::Modal => (s.modal_x, s.modal_y, s.modal_blur),
        };
        ShadowSpec {
            x,
            y,
            blur,
            color: Color::BLACK.with_alpha(self.panel_shadow_opacity),
        }
    }

    pub fn frame_spec(&self, tier: FrameTier) -> FrameSpec {
        self.frame.spec(tier)
    }

    /// Applies a new accent and every token that follows it by default
    /// (DESIGN.md §6.6: "Accent drives all active tints unless overridden").
    pub fn set_accent(&mut self, accent: Color) {
        let old = self.accent;
        self.accent = accent;
        for path in ACCENT_FOLLOWERS {
            if self.get(path).and_then(TokenValue::as_color) == Some(old) {
                self.set(path, TokenValue::Color(accent));
            }
        }
    }
}

/// Tokens that track `accent` when they were equal to it before the change.
pub const ACCENT_FOLLOWERS: &[&str] = &[
    "text.active",
    "button.active_bg",
    "slider.active_bg",
    "switch.active_bg",
    "scrollbar.thumb",
    "handle.handle_color",
    "node.wire",
    "node.wire_preview",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_path_round_trips() {
        let mut t = Theme::duckx_light();
        for info in TOKENS {
            let v = t.get(info.path).expect(info.path);
            assert_eq!(v.kind(), info.kind, "{}", info.path);
            assert!(t.set(info.path, v), "{}", info.path);
        }
        assert!(t.get("nope").is_none());
        assert!(!t.set("accent", TokenValue::Number(1.0)));
    }

    #[test]
    fn token_paths_are_unique() {
        let mut paths: Vec<_> = TOKENS.iter().map(|t| t.path).collect();
        paths.sort();
        let len = paths.len();
        paths.dedup();
        assert_eq!(paths.len(), len);
    }

    #[test]
    fn accent_propagates() {
        let blue = Color::hex(0x3a86ff);

        let mut dark = Theme::duckx_dark();
        let dark_active_fg = dark.button.active_fg;
        dark.set_accent(blue);
        assert_eq!(dark.switch_active_bg, blue);
        assert_eq!(dark.button.active_bg, blue);
        assert_eq!(dark.button.active_fg, dark_active_fg);
        assert_ne!(dark.button.active_fg, blue);

        let mut light = Theme::duckx_light();
        let light_active_bg = light.button.active_bg;
        let light_active_fg = light.button.active_fg;
        light.set_accent(blue);
        assert_eq!(light.switch_active_bg, blue);
        assert_eq!(light.slider.active_bg, blue);
        assert_eq!(light.button.active_bg, light_active_bg);
        assert_eq!(light.button.active_fg, light_active_fg);
    }

    #[test]
    fn swatches_extract_five_canonical_colors() {
        let t = Theme::duckx_dark();
        let s = t.swatches();
        assert_eq!(s.canvas_bg, t.canvas.bg);
        assert_eq!(s.panel_bg, t.panel.bg);
        assert_eq!(s.text_primary, t.text.primary);
        assert_eq!(s.text_secondary, t.text.secondary);
        assert_eq!(s.accent, t.accent);
        assert_eq!(
            s.as_array(),
            [
                t.canvas.bg,
                t.panel.bg,
                t.text.primary,
                t.text.secondary,
                t.accent
            ]
        );
    }

    #[test]
    fn set_frame_rules_derives_valid_radii() {
        let mut t = Theme::duckx_dark();
        t.set_frame_rules(FrameRuleInputs {
            small_radius: 4.0,
            medium_padding: 6.0,
            large_padding: 10.0,
            radius_min: 2.0,
        });
        assert!(t.frame.is_valid());
        assert_eq!(t.frame.small.radius, 4.0);
        assert_eq!(t.frame.medium.radius, 10.0);
        assert_eq!(t.frame.large.radius, 20.0);
    }

    #[test]
    fn blur_fallback_respects_zero_blur_and_lifts_positive_blur() {
        let mut zero_blur = Theme::duckx_dark();
        zero_blur.panel.blur = 0.0;
        assert_eq!(
            zero_blur.panel_surface_with_blur_fallback(),
            zero_blur.panel_surface()
        );

        for t in [Theme::duckx_light(), Theme::duckx_dark()] {
            assert!(t.panel.blur > 0.0);
            assert!(
                t.panel_surface_with_blur_fallback().a >= t.panel_surface().a,
                "{}: expected blur fallback alpha >= panel alpha",
                t.name
            );
        }
    }

    #[test]
    fn default_socket_colors_come_from_accent_palette() {
        let palette = crate::presets::accent_palette();
        for t in [Theme::duckx_light(), Theme::duckx_dark()] {
            assert_eq!(t.node.socket_stack.width, 11.0);
            assert_eq!(t.node.wire_width, 1.5);
            for c in [
                t.node.socket.number,
                t.node.socket.text,
                t.node.socket.color,
                t.node.socket.image,
                t.node.socket.vec2,
                t.node.socket.bool,
                t.node.socket.path,
                t.node.socket.style,
            ] {
                assert!(
                    palette.contains(&c),
                    "socket color {} not found in ACCENT_PALETTE",
                    c.to_hex()
                );
            }
        }
    }

    #[test]
    fn vector_axis_colors_helpers_and_tokens_work() {
        let mut light = Theme::duckx_light();
        assert_eq!(light.vector.get(0), Some(light.vector.x));
        assert_eq!(light.vector.get(1), Some(light.vector.y));
        assert_eq!(light.vector.get(2), Some(light.vector.z));
        assert_eq!(light.vector.get(3), Some(light.vector.w));
        assert_eq!(light.vector.get(4), None);
        assert_eq!(
            light.vector.as_array(),
            [
                light.vector.x,
                light.vector.y,
                light.vector.z,
                light.vector.w
            ]
        );
        assert_eq!(light.vector.take(2), vec![light.vector.x, light.vector.y]);
        assert_eq!(
            light.vector.take(6),
            vec![
                light.vector.x,
                light.vector.y,
                light.vector.z,
                light.vector.w
            ]
        );

        for (path, expected) in [
            ("vector.x", light.vector.x),
            ("vector.y", light.vector.y),
            ("vector.z", light.vector.z),
            ("vector.w", light.vector.w),
        ] {
            assert_eq!(light.get(path), Some(TokenValue::Color(expected)));
        }

        let custom = Color::hex(0x112233);
        assert!(light.set("vector.z", TokenValue::Color(custom)));
        assert_eq!(light.vector.z, custom);
        assert_eq!(light.get("vector.z"), Some(TokenValue::Color(custom)));
    }

    #[test]
    fn default_selection_width_is_one_px() {
        assert_eq!(Theme::duckx_light().handle.selection_width, 1.0);
        assert_eq!(Theme::duckx_dark().handle.selection_width, 1.0);
    }

    #[test]
    fn theme_scaled_scales_metrics_and_preserves_nested_curves() {
        let base = Theme::duckx_light();
        let scaled = base.scaled(1.5);
        assert!((scaled.ui_scale - 1.5).abs() < 1e-4);
        assert!((scaled.typography.base - base.typography.base * 1.5).abs() < 1e-4);
        assert!((scaled.node.socket_stack.width - base.node.socket_stack.width * 1.5).abs() < 1e-4);
        assert_eq!(
            scaled
                .control_sizes(crate::scale::Density::Desktop)
                .button_sm,
            base.control_sizes(crate::scale::Density::Desktop).button_sm * 1.5
        );
        assert!(scaled.frame.is_valid());
    }

    #[test]
    fn motion_duration_helpers_sanitize_and_convert() {
        let m = Motion {
            fast: 120.0,
            base: 180.0,
            slow: 240.0,
        };
        assert_eq!(m.ms(MotionDuration::Fast), 120.0);
        assert_eq!(m.ms(MotionDuration::Base), 180.0);
        assert_eq!(m.ms(MotionDuration::Slow), 240.0);
        assert_eq!(m.fast_duration(), std::time::Duration::from_millis(120));
        assert_eq!(m.base_duration(), std::time::Duration::from_millis(180));
        assert_eq!(m.slow_duration(), std::time::Duration::from_millis(240));

        let edge = Motion {
            fast: -50.0,
            base: f32::NAN,
            slow: 99_999.0,
        };
        assert_eq!(edge.ms(MotionDuration::Fast), 0.0);
        assert_eq!(edge.fast_duration(), std::time::Duration::ZERO);
        assert_eq!(edge.ms(MotionDuration::Base), 180.0);
        assert_eq!(edge.ms(MotionDuration::Slow), 5000.0);
        assert_eq!(edge.slow_duration(), std::time::Duration::from_secs(5));
    }
}
