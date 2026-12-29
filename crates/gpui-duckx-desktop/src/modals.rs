//! Desktop modal & panel chrome: `SettingsModal`, `AssetsPanel`, `FindModal`, `NewDocumentModal` (DESIGN.md §9.2).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, FocusHandle, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    ScrollHandle, SharedString, Size, Styled, Window, div, img, px, size,
};
use gpui_duckx_primitives::{
    Badge, Button, Column, Divider, Frame, Icon, Modal, ModalBackdrop, ModalGeometry, NumberInput,
    Row, Scrollbar, SegmentedControl, SegmentedOption, Slider, SurfaceKind, Switch, Text, TextInput,
    resolve_theme, to_hsla,
};
use gpui_duckx_theme::{
    Color, DEFAULT_CAMERA_SMOOTHNESS, Density, FrameTier, GridStyle, MotionPreference, Theme,
    TokenValue, layout,
};

use crate::ai_providers::{
    AiProvidersEvent, AiProvidersEventCallback, AiProvidersPanel, AiProvidersProps,
};
use crate::models_plugins::{
    AddonsPanel, ModelsPluginsEvent, ModelsPluginsEventCallback, ModelsPluginsPanel,
    ModelsPluginsProps, ModelsPluginsSection,
};
use crate::shortcuts::{ShortcutEntry, default_shortcuts, render_shortcuts_tab};
use crate::theme_editor::{ThemeEditor, ThemeEditorEvent, ThemeEditorProps, ThemeEventCallback};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Ai,
    Addons,
    Shortcuts,
    /// App name, version, update check, and repository link. Always the last tab.
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Ai,
        SettingsTab::Addons,
        SettingsTab::Shortcuts,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Ai => "AI",
            SettingsTab::Addons => "Add-ons",
            SettingsTab::Shortcuts => "Shortcuts",
            SettingsTab::About => "About",
        }
    }
}

/// Tone of the update status line in Settings → About.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatusTone {
    #[default]
    Neutral,
    Success,
    Info,
    Error,
}

/// Settings → About content. The app owns the update check; this is display state only.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsAboutProps {
    pub app_name: SharedString,
    /// Display version, such as `0.1.0`.
    pub version: SharedString,
    /// One-line tagline shown under the app name.
    pub description: SharedString,
    /// Attribution line, such as "Made by Kanong (@Manuree)".
    pub author: SharedString,
    pub repo_url: SharedString,
    /// A check is running; the Update button shows a busy label and is disabled.
    pub checking: bool,
    /// A newer release is known (display label such as `v0.3.2`).
    pub update_available: Option<SharedString>,
    /// Result of the last check started from this tab, such as "You're up to date".
    pub status: Option<(UpdateStatusTone, SharedString)>,
    /// Local-time label of the last successful check.
    pub last_checked: Option<SharedString>,
}

impl Default for SettingsAboutProps {
    fn default() -> Self {
        Self {
            app_name: "Duckx Canvas".into(),
            version: "0.0.0".into(),
            description: SharedString::default(),
            author: SharedString::default(),
            repo_url: SharedString::default(),
            checking: false,
            update_available: None,
            status: None,
            last_checked: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SettingsModalProps {
    pub active_tab: SettingsTab,
    pub show_grid: bool,
    pub grid_style: GridStyle,
    pub snap_to_grid: bool,
    pub topbar_recent_enabled: bool,
    pub panel_opacity: f32,
    pub bento_gap: f32,
    pub motion_preference: MotionPreference,
    pub camera_smoothness: f32,
    pub ai_providers: AiProvidersProps,
    pub models_plugins: ModelsPluginsProps,
    pub accent_picker_open: bool,
    pub theme_editor: ThemeEditorProps,
    pub shortcuts: Vec<ShortcutEntry>,
    pub about: SettingsAboutProps,
}

impl Default for SettingsModalProps {
    fn default() -> Self {
        Self {
            active_tab: SettingsTab::General,
            show_grid: true,
            grid_style: GridStyle::Lines,
            snap_to_grid: true,
            topbar_recent_enabled: false,
            panel_opacity: 0.85,
            bento_gap: layout::CANVAS_BENTO_GAP,
            motion_preference: MotionPreference::System,
            camera_smoothness: DEFAULT_CAMERA_SMOOTHNESS,
            ai_providers: AiProvidersProps::default(),
            models_plugins: ModelsPluginsProps::default(),
            accent_picker_open: false,
            theme_editor: ThemeEditorProps::default(),
            shortcuts: default_shortcuts(),
            about: SettingsAboutProps::default(),
        }
    }
}

type SettingsTabCallback = Rc<dyn Fn(SettingsTab, &mut Window, &mut App)>;
type AssetsTabCallback = Rc<dyn Fn(AssetsTab, &mut Window, &mut App)>;
type BoolCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type FloatCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type GridStyleCallback = Rc<dyn Fn(GridStyle, &mut Window, &mut App)>;
type MotionPreferenceCallback = Rc<dyn Fn(MotionPreference, &mut Window, &mut App)>;
type ColorCallback = Rc<dyn Fn(Color, &mut Window, &mut App)>;
type StringCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
type SharedStringCallback = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type GeometryCallback = Rc<dyn Fn(ModalGeometry, &mut Window, &mut App)>;

/// Settings dialog with TabStrip navigation and Frame System preview (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct SettingsModal {
    props: SettingsModalProps,
    width: Option<Pixels>,
    geometry: Option<ModalGeometry>,
    draggable: bool,
    resizable: bool,
    on_tab: Option<SettingsTabCallback>,
    on_toggle_grid: Option<BoolCallback>,
    on_grid_style: Option<GridStyleCallback>,
    on_toggle_snap: Option<BoolCallback>,
    on_toggle_topbar_recent: Option<BoolCallback>,
    on_panel_opacity: Option<FloatCallback>,
    on_bento_gap: Option<FloatCallback>,
    on_motion_preference: Option<MotionPreferenceCallback>,
    on_camera_smoothness: Option<FloatCallback>,
    on_accent_change: Option<ColorCallback>,
    on_toggle_accent_picker: Option<ActionCallback>,
    on_theme_event: Option<ThemeEventCallback>,
    on_ai_provider_event: Option<AiProvidersEventCallback>,
    on_models_plugins_event: Option<ModelsPluginsEventCallback>,
    on_geometry_change: Option<GeometryCallback>,
    on_check_update: Option<ActionCallback>,
    on_open_url: Option<SharedStringCallback>,
    on_close: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl SettingsModal {
    pub fn default_geometry(viewport: Size<Pixels>) -> ModalGeometry {
        ModalGeometry::centered(
            viewport,
            size(px(600.0), px(640.0)),
            size(px(440.0), px(420.0)),
        )
    }

    pub fn new(props: SettingsModalProps) -> Self {
        Self {
            props,
            width: None,
            geometry: None,
            draggable: true,
            resizable: true,
            on_tab: None,
            on_toggle_grid: None,
            on_grid_style: None,
            on_toggle_snap: None,
            on_toggle_topbar_recent: None,
            on_panel_opacity: None,
            on_bento_gap: None,
            on_motion_preference: None,
            on_camera_smoothness: None,
            on_accent_change: None,
            on_toggle_accent_picker: None,
            on_theme_event: None,
            on_ai_provider_event: None,
            on_models_plugins_event: None,
            on_geometry_change: None,
            on_check_update: None,
            on_open_url: None,
            on_close: None,
            theme: None,
            density: None,
        }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn floating(mut self, geometry: ModalGeometry) -> Self {
        self.geometry = Some(geometry);
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn on_geometry_change(
        mut self,
        cb: impl Fn(ModalGeometry, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_geometry_change = Some(Rc::new(cb));
        self
    }

    pub fn on_tab(mut self, cb: impl Fn(SettingsTab, &mut Window, &mut App) + 'static) -> Self {
        self.on_tab = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_grid(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_grid = Some(Rc::new(cb));
        self
    }

    pub fn on_grid_style(
        mut self,
        cb: impl Fn(GridStyle, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_grid_style = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_snap(mut self, cb: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_snap = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_topbar_recent(
        mut self,
        cb: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_topbar_recent = Some(Rc::new(cb));
        self
    }

    pub fn on_panel_opacity(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_panel_opacity = Some(Rc::new(cb));
        self
    }

    pub fn on_bento_gap(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_bento_gap = Some(Rc::new(cb));
        self
    }

    pub fn on_motion_preference(
        mut self,
        cb: impl Fn(MotionPreference, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_motion_preference = Some(Rc::new(cb));
        self
    }

    pub fn on_camera_smoothness(
        mut self,
        cb: impl Fn(f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_camera_smoothness = Some(Rc::new(cb));
        self
    }

    pub fn on_accent_change(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_accent_change = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_accent_picker(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_accent_picker = Some(Rc::new(cb));
        self
    }

    pub fn on_theme_event(
        mut self,
        cb: impl Fn(ThemeEditorEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_theme_event = Some(Rc::new(cb));
        self
    }

    pub fn on_ai_provider_event(
        mut self,
        cb: impl Fn(AiProvidersEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_ai_provider_event = Some(Rc::new(cb));
        self
    }

    pub fn on_models_plugins_event(
        mut self,
        cb: impl Fn(ModelsPluginsEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_models_plugins_event = Some(Rc::new(cb));
        self
    }

    /// About tab Update button: check for updates (or open the known update).
    pub fn on_check_update(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_check_update = Some(Rc::new(cb));
        self
    }

    /// About tab links (the repository URL). The app opens it in the browser.
    pub fn on_open_url(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_url = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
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

fn render_about_tab(
    about: SettingsAboutProps,
    on_check_update: Option<ActionCallback>,
    on_open_url: Option<SharedStringCallback>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let small_r = px(theme.frame.radius(FrameTier::Small));

    let hero_logo = if theme.appearance.is_dark() {
        "assets/icons/duckx/duckx_icon_128_w.png"
    } else {
        "assets/icons/duckx/duckx_icon_128_b.png"
    };
    let hero_mark = px(128.0);
    let hero_gap = px(theme.frame.gap(FrameTier::Medium) * 2.0);
    let hero = div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .gap(hero_gap)
        .child(
            img(hero_logo)
                .w(hero_mark)
                .h(hero_mark)
                .flex_shrink_0()
                .rounded(small_r),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(theme.frame.gap(FrameTier::Small)))
                .child(
                    Text::new(about.app_name)
                        .lg()
                        .semibold()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(about.description)
                        .sm()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(about.author)
                        .xs()
                        .medium()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new(format!("Version {}", about.version))
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
        );

    let (button_label, button_icon) = if about.checking {
        ("Checking…", "refresh")
    } else if about.update_available.is_some() {
        ("Update", "download")
    } else {
        ("Check for Updates", "refresh")
    };
    let mut update_btn = Button::new(button_label)
        .id("settings-about-update")
        .icon(button_icon)
        .disabled(about.checking)
        .theme(theme.clone())
        .density(density);
    if about.update_available.is_some() {
        update_btn = update_btn.primary();
    }
    if let Some(cb) = on_check_update
        && !about.checking
    {
        update_btn = update_btn.on_click(move |w, cx| cb(w, cx));
    }

    let status_line = if let Some(version) = about.update_available.clone() {
        Some((
            UpdateStatusTone::Info,
            SharedString::from(format!("{version} is available")),
        ))
    } else {
        about.status.clone()
    };
    let mut status_col = div().flex_1().min_w(px(140.0)).flex().flex_col();
    status_col = match status_line {
        Some((tone, message)) => {
            let color = match tone {
                UpdateStatusTone::Neutral => theme.text.secondary,
                UpdateStatusTone::Success => theme.status.success,
                UpdateStatusTone::Info => theme.status.info,
                UpdateStatusTone::Error => theme.status.error,
            };
            status_col.child(
                Text::new(message)
                    .md()
                    .medium()
                    .color(color)
                    .theme(theme.clone()),
            )
        }
        None => status_col.child(
            Text::new("Updates")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        ),
    };
    status_col = status_col.child(
        Text::new(match about.last_checked {
            Some(at) => SharedString::from(format!("Last checked {at}")),
            None => SharedString::from("Not checked yet"),
        })
        .xs()
        .muted()
        .theme(theme.clone()),
    );

    let update_row = Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_medium()
        .theme(theme.clone())
        .child(status_col)
        .child(update_btn);

    let repo_label: SharedString = about
        .repo_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .to_string()
        .into();
    let mut repo_btn = Button::new(repo_label)
        .id("settings-about-repo")
        .icon("brand-github")
        .ghost()
        .tooltip("Open in browser")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_open_url {
        let url = about.repo_url.clone();
        repo_btn = repo_btn.on_click(move |w, cx| cb(url.clone(), w, cx));
    }
    let repo_row = Row::new()
        .fill()
        .wrap()
        .justify_between()
        .gap_medium()
        .theme(theme.clone())
        .child(
            Text::new("Source code")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        )
        .child(repo_btn);

    Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(hero),
        )
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(update_row),
        )
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(repo_row),
        )
        .into_any_element()
}

fn general_section_header(
    icon: &'static str,
    title: &'static str,
    subtitle: &'static str,
    theme: &Theme,
    density: Density,
) -> gpui::Div {
    let sizes = density.sizes();
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(theme.frame.gap(FrameTier::Medium)))
        .child(
            div().flex_shrink_0().child(
                Icon::new(icon)
                    .size(px(sizes.icon_small))
                    .color(theme.text.secondary)
                    .theme(theme.clone()),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    Text::new(title)
                        .md()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(Text::new(subtitle).xs().muted().theme(theme.clone())),
        )
}

fn camera_smoothness_feel_label(smoothness: f32) -> &'static str {
    let v = smoothness.clamp(0.0, 1.0);
    if v <= 0.005 {
        "Instant"
    } else if v <= 0.35 {
        "Snappy"
    } else if v <= 0.70 {
        "Smooth"
    } else {
        "Cinematic"
    }
}

#[allow(clippy::too_many_arguments)]
fn render_general_tab(
    props: &SettingsModalProps,
    on_toggle_grid: Option<BoolCallback>,
    on_grid_style: Option<GridStyleCallback>,
    on_toggle_snap: Option<BoolCallback>,
    on_toggle_topbar_recent: Option<BoolCallback>,
    on_bento_gap: Option<FloatCallback>,
    on_motion_preference: Option<MotionPreferenceCallback>,
    on_camera_smoothness: Option<FloatCallback>,
    theme: &Theme,
    density: Density,
) -> AnyElement {
    let mut sw_grid = Switch::new("set-grid", props.show_grid)
        .label("Show workspace grid")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_toggle_grid {
        sw_grid = sw_grid.on_toggle(move |v, w, cx| cb(v, w, cx));
    }

    let mut grid_style_control = SegmentedControl::new(
        "set-grid-style",
        GridStyle::ALL
            .iter()
            .map(|s| SegmentedOption::new(s.label()))
            .collect(),
        props.grid_style.index(),
    )
    .disabled(!props.show_grid)
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_grid_style {
        grid_style_control = grid_style_control.on_select(move |ix, w, cx| {
            if let Some(style) = GridStyle::from_index(ix) {
                cb(style, w, cx);
            }
        });
    }

    let mut sw_snap = Switch::new("set-snap", props.snap_to_grid)
        .label("Snap objects to grid")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_toggle_snap {
        sw_snap = sw_snap.on_toggle(move |v, w, cx| cb(v, w, cx));
    }

    let mut gap_input = NumberInput::new("set-bento", props.bento_gap, 0.0..=64.0)
        .step(2.0)
        .precision(0)
        .unit("px")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_bento_gap {
        gap_input = gap_input.on_change(move |v, w, cx| cb(v, w, cx));
    }

    let canvas_card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(general_section_header(
            "grid-dots",
            "Canvas & Grid",
            "Workspace grid, snapping, and auto-layout spacing.",
            theme,
            density,
        ))
        .child(Divider::horizontal().theme(theme.clone()))
        .child(sw_grid)
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .justify_between()
                .child(
                    Text::new("Grid Style")
                        .md()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(grid_style_control),
        )
        .child(sw_snap)
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.0))
                        .flex()
                        .flex_col()
                        .child(
                            Text::new("Bento Auto-Layout Gap")
                                .md()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Text::new("Spacing between items arranged with Bento layout")
                                .xs()
                                .muted()
                                .theme(theme.clone()),
                        ),
                )
                .child(gap_input),
        );

    let mut sw_topbar_recent = Switch::new("set-topbar-recent", props.topbar_recent_enabled)
        .label("Show recent files in top bar")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_toggle_topbar_recent {
        sw_topbar_recent = sw_topbar_recent.on_toggle(move |v, w, cx| cb(v, w, cx));
    }

    let chrome_card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(general_section_header(
            "layout-navbar",
            "Workspace Chrome",
            "Top bar shortcuts and file navigation.",
            theme,
            density,
        ))
        .child(Divider::horizontal().theme(theme.clone()))
        .child(sw_topbar_recent);

    let mut motion_control = SegmentedControl::new(
        "set-motion-pref",
        MotionPreference::ALL
            .iter()
            .map(|p| SegmentedOption::new(p.label()))
            .collect(),
        props.motion_preference.index(),
    )
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_motion_preference {
        motion_control = motion_control.on_select(move |ix, w, cx| {
            if let Some(pref) = MotionPreference::from_index(ix) {
                cb(pref, w, cx);
            }
        });
    }

    let smoothness = props.camera_smoothness.clamp(0.0, 1.0);
    let mut smoothness_slider = Slider::new(
        "set-camera-smoothness",
        (smoothness * 100.0).round(),
        0.0..=100.0,
    )
    .label(camera_smoothness_feel_label(smoothness))
    .unit("%")
    .precision(0)
    .width(px(200.0))
    .disabled(props.motion_preference == MotionPreference::Reduced)
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_camera_smoothness {
        smoothness_slider = smoothness_slider.on_change(move |pct, w, cx| {
            cb((pct.round() / 100.0).clamp(0.0, 1.0), w, cx);
        });
    }

    let motion_card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(general_section_header(
            "sparkles",
            "Interface & Motion",
            "Animations, transitions, and reduced-motion behavior.",
            theme,
            density,
        ))
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.0))
                        .flex()
                        .flex_col()
                        .child(Text::new("UI Motion").md().primary().theme(theme.clone()))
                        .child(
                            Text::new("Follow OS setting, force full motion, or reduce animations")
                                .xs()
                                .muted()
                                .theme(theme.clone()),
                        ),
                )
                .child(motion_control),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Row::new()
                .fill()
                .wrap()
                .gap_small()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.0))
                        .flex()
                        .flex_col()
                        .child(
                            Text::new("Camera Smoothness")
                                .md()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Text::new("Spring glide for Bookmarks, Assets focus, and AI follow")
                                .xs()
                                .muted()
                                .theme(theme.clone()),
                        ),
                )
                .child(smoothness_slider),
        );

    Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .density(density)
        .child(canvas_card)
        .child(chrome_card)
        .child(motion_card)
        .into_any_element()
}

const SETTINGS_COMPACT_TAB_WIDTH: f32 = 560.0;

fn settings_uses_compact_tabs(modal_width: Pixels) -> bool {
    modal_width.as_f32() < SETTINGS_COMPACT_TAB_WIDTH
}

impl RenderOnce for SettingsModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let props = self.props;

        let modal_width = if let Some(geom) = self.geometry {
            geom.size.width
        } else {
            self.width.unwrap_or(px(600.0))
        };
        let inner_width = (modal_width - px(theme.frame.large.padding * 2.0 + 2.0)).max(px(0.0));
        let compact_tabs = settings_uses_compact_tabs(modal_width);

        let mut tab_row = Frame::medium()
            .transparent()
            .row()
            .wrap()
            .fill_width()
            .min_w_0()
            .theme(theme.clone())
            .density(density);

        for tab in SettingsTab::ALL {
            let mut btn = Button::tab_strip(tab.label())
                .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                .selected(props.active_tab == tab)
                .theme(theme.clone())
                .density(density);
            if compact_tabs {
                btn = btn.medium();
            }
            if let Some(ref cb) = self.on_tab {
                let f = cb.clone();
                btn = btn.on_click(move |w, cx| f(tab, w, cx));
            }
            tab_row = tab_row.child(btn);
        }

        let is_floating = self.geometry.is_some();

        let section: gpui::AnyElement = match props.active_tab {
            SettingsTab::Appearance => {
                let mut editor = ThemeEditor::new(props.theme_editor)
                    .framed(false)
                    .available_width(inner_width)
                    .body_height(px(460.0))
                    .fill_height(is_floating)
                    .theme(theme.clone())
                    .density(density);

                if let Some(cb) = self.on_theme_event {
                    editor = editor.on_event(move |ev, w, cx| cb(ev, w, cx));
                } else {
                    let on_accent = self.on_accent_change;
                    let on_panel_op = self.on_panel_opacity;
                    let on_toggle_picker = self.on_toggle_accent_picker;
                    editor = editor.on_event(move |ev, w, cx| match ev {
                        ThemeEditorEvent::SetAccent(c) => {
                            if let Some(ref f) = on_accent {
                                f(c, w, cx);
                            }
                        }
                        ThemeEditorEvent::SetToken {
                            path,
                            value: TokenValue::Number(v),
                        } if path.as_ref() == "panel.opacity" => {
                            if let Some(ref f) = on_panel_op {
                                f(v, w, cx);
                            }
                        }
                        ThemeEditorEvent::ToggleColorPicker(path) if path.as_ref() == "accent" => {
                            if let Some(ref f) = on_toggle_picker {
                                f(w, cx);
                            }
                        }
                        _ => {}
                    });
                }

                editor.into_any_element()
            }
            SettingsTab::Shortcuts => {
                render_shortcuts_tab(&props.shortcuts, is_floating, &theme, density, window, cx)
            }
            other_tab => {
                let inner: gpui::AnyElement = match other_tab {
                    SettingsTab::General => render_general_tab(
                        &props,
                        self.on_toggle_grid,
                        self.on_grid_style,
                        self.on_toggle_snap,
                        self.on_toggle_topbar_recent,
                        self.on_bento_gap,
                        self.on_motion_preference,
                        self.on_camera_smoothness,
                        &theme,
                        density,
                    ),
                    SettingsTab::Ai => {
                        let active_section = props.models_plugins.active_section;
                        let selected_idx = ModelsPluginsSection::ALL
                            .iter()
                            .position(|&s| s == active_section)
                            .unwrap_or(0);
                        let mut section_control = SegmentedControl::new(
                            "ai-section-tabs",
                            ModelsPluginsSection::ALL
                                .iter()
                                .map(|s| SegmentedOption::new(s.label()))
                                .collect(),
                            selected_idx,
                        )
                        .theme(theme.clone())
                        .density(density);
                        if let Some(ref cb) = self.on_models_plugins_event {
                            let f = cb.clone();
                            section_control = section_control.on_select(move |idx, w, cx| {
                                let sec = ModelsPluginsSection::ALL
                                    .get(idx)
                                    .copied()
                                    .unwrap_or(ModelsPluginsSection::Providers);
                                f(ModelsPluginsEvent::SelectSection(sec), w, cx);
                            });
                        }

                        let body: gpui::AnyElement = match active_section {
                            ModelsPluginsSection::Providers => {
                                let mut panel = AiProvidersPanel::new(props.ai_providers)
                                    .theme(theme.clone())
                                    .density(density);
                                if let Some(cb) = self.on_ai_provider_event {
                                    panel = panel.on_event(move |ev, w, cx| cb(ev, w, cx));
                                }
                                panel.into_any_element()
                            }
                            ModelsPluginsSection::Models | ModelsPluginsSection::ToolsPresets => {
                                let mut panel = ModelsPluginsPanel::new(props.models_plugins)
                                    .show_section_tabs(false)
                                    .theme(theme.clone())
                                    .density(density);
                                if let Some(cb) = self.on_models_plugins_event {
                                    panel = panel.on_event(move |ev, w, cx| cb(ev, w, cx));
                                }
                                panel.into_any_element()
                            }
                        };

                        Column::new()
                            .fill()
                            .gap_large()
                            .theme(theme.clone())
                            .density(density)
                            .child(section_control)
                            .child(body)
                            .into_any_element()
                    }
                    SettingsTab::Addons => {
                        let mut panel = AddonsPanel::new(props.models_plugins)
                            .theme(theme.clone())
                            .density(density);
                        if let Some(cb) = self.on_models_plugins_event {
                            panel = panel.on_event(move |ev, w, cx| cb(ev, w, cx));
                        }
                        panel.into_any_element()
                    }
                    SettingsTab::About => render_about_tab(
                        props.about.clone(),
                        self.on_check_update.clone(),
                        self.on_open_url.clone(),
                        &theme,
                        density,
                    ),
                    SettingsTab::Appearance | SettingsTab::Shortcuts => unreachable!(),
                };
                if is_floating {
                    let handle = window
                        .use_keyed_state(
                            SharedString::from("settings-tab-scroll-handle"),
                            cx,
                            |_, _| ScrollHandle::new(),
                        )
                        .read(cx)
                        .clone();
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("settings-tab-scroll")
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_y_scroll()
                                .track_scroll(&handle)
                                .on_scroll(|_, window, cx| {
                                    cx.stop_propagation();
                                    window.refresh();
                                })
                                .child(inner),
                        )
                        .child(
                            gpui_duckx_primitives::ScrollEdgeFade::vertical(&handle)
                                .surface(SurfaceKind::Modal)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .into_any_element()
                } else {
                    inner
                }
            }
        };

        let mut done_btn = Button::new("Done")
            .id("settings-done")
            .primary()
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = self.on_close {
            let f = cb.clone();
            done_btn = done_btn.on_click(move |w, cx| f(w, cx));
        }

        let mut modal = Modal::new("Settings")
            .id("settings-modal")
            .icon("settings")
            .subtitle("Preferences, Theme Manager & Frame System")
            .tab_bar(tab_row)
            .theme(theme)
            .density(density)
            .child(section)
            .action(done_btn);

        if let Some(geom) = self.geometry {
            modal = modal
                .floating(geom)
                .draggable(self.draggable)
                .resizable(self.resizable);
            if let Some(cb) = self.on_geometry_change {
                modal = modal.on_geometry_change(move |g, w, cx| cb(g, w, cx));
            }
        } else {
            modal = modal.width(modal_width);
        }

        if let Some(cb) = self.on_close {
            modal = modal.on_close(move |w, cx| cb(w, cx));
        }
        modal
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssetsTab {
    #[default]
    Assets,
    Svg,
    Png,
    Emoji,
    Palette,
}

impl AssetsTab {
    pub const ALL: [AssetsTab; 5] = [
        AssetsTab::Assets,
        AssetsTab::Svg,
        AssetsTab::Png,
        AssetsTab::Emoji,
        AssetsTab::Palette,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AssetsTab::Assets => "Assets",
            AssetsTab::Svg => "SVG",
            AssetsTab::Png => "PNG",
            AssetsTab::Emoji => "Emoji",
            AssetsTab::Palette => "Palette",
        }
    }

    pub fn index(self) -> usize {
        match self {
            AssetsTab::Assets => 0,
            AssetsTab::Svg => 1,
            AssetsTab::Png => 2,
            AssetsTab::Emoji => 3,
            AssetsTab::Palette => 4,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(AssetsTab::Assets)
    }

    pub fn empty_label(self) -> &'static str {
        match self {
            AssetsTab::Assets => "No assets yet",
            AssetsTab::Svg => "No SVGs found",
            AssetsTab::Png => "No PNGs found",
            AssetsTab::Emoji => "No emoji found",
            AssetsTab::Palette => "No palettes yet",
        }
    }
}

/// One row in the Assets tab. The parent owns identity and the click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetEntry {
    id: SharedString,
    label: SharedString,
    icon: SharedString,
}

impl AssetEntry {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: "photo".into(),
        }
    }

    pub fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = name.into();
        self
    }

    pub fn id(&self) -> &SharedString {
        &self.id
    }

    pub fn label(&self) -> &SharedString {
        &self.label
    }
}

/// Right-edge Assets column: Object Info card, then `Assets | SVG | PNG | Emoji` (DESIGN.md §9.2).
///
/// The panel lists [`AssetEntry`] rows on the Assets tab and shows an empty hint on the
/// other tabs. Pass [`.body`](AssetsPanel::body) when a tab owns its own browser.
#[derive(IntoElement)]
pub struct AssetsPanel {
    active_tab: AssetsTab,
    object_rows: Vec<(SharedString, SharedString)>,
    object_name_editor: Option<AnyElement>,
    object_tags: Vec<SharedString>,
    items: Vec<AssetEntry>,
    selected: Option<SharedString>,
    header_extension: Option<AnyElement>,
    body: Option<AnyElement>,
    content_scroll: bool,
    width: f32,
    height: Option<Pixels>,
    on_tab: Option<AssetsTabCallback>,
    on_close: Option<ActionCallback>,
    on_select: Option<SharedStringCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl AssetsPanel {
    pub fn new(active_tab: AssetsTab) -> Self {
        Self {
            active_tab,
            object_rows: Vec::new(),
            object_name_editor: None,
            object_tags: Vec::new(),
            items: Vec::new(),
            selected: None,
            header_extension: None,
            body: None,
            content_scroll: true,
            width: layout::ASSETS_PANEL_WIDTH,
            height: None,
            on_tab: None,
            on_close: None,
            on_select: None,
            theme: None,
            density: None,
        }
    }

    pub fn object_rows(
        mut self,
        rows: impl IntoIterator<Item = (impl Into<SharedString>, impl Into<SharedString>)>,
    ) -> Self {
        self.object_rows = rows
            .into_iter()
            .map(|(label, value)| (label.into(), value.into()))
            .collect();
        self
    }

    /// Optional wrapped monospace chips rendered below the Object Info rows (e.g. image channels).
    pub fn object_tags(
        mut self,
        tags: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.object_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Optional custom element rendered as the value of the `"Name"` row in Object Info.
    pub fn object_name_editor(mut self, editor: impl IntoElement) -> Self {
        self.object_name_editor = Some(editor.into_any_element());
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = AssetEntry>) -> Self {
        self.items = items.into_iter().collect();
        self
    }

    pub fn selected(mut self, id: Option<SharedString>) -> Self {
        self.selected = id;
        self
    }

    /// Pinned header controls rendered between the tabs and the scrolling body.
    pub fn header_extension(mut self, extension: impl IntoElement) -> Self {
        self.header_extension = Some(extension.into_any_element());
        self
    }

    /// Enables or disables the built-in vertical scroll container on the tab body.
    ///
    /// Set to `false` when `.body(...)` owns its own virtualized scroll handle.
    pub fn content_scroll(mut self, enabled: bool) -> Self {
        self.content_scroll = enabled;
        self
    }

    /// Replaces the tab body. The parent supplies SVG, PNG, or emoji browsers.
    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Fixed height for previews. The canvas column leaves this unset and fills the edge.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn on_tab(mut self, cb: impl Fn(AssetsTab, &mut Window, &mut App) + 'static) -> Self {
        self.on_tab = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
        self
    }

    pub fn on_select(mut self, cb: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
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

/// Small icon button that brings the Assets column back (`scan-cube`).
#[derive(IntoElement)]
pub struct AssetsReopenButton {
    on_click: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl Default for AssetsReopenButton {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetsReopenButton {
    pub fn new() -> Self {
        Self {
            on_click: None,
            theme: None,
            density: None,
        }
    }

    pub fn on_click(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(cb));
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

impl RenderOnce for AssetsReopenButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let mut button = Button::icon_square("scan-cube")
            .id("assets-reopen")
            .small()
            .tooltip("Assets")
            .tooltip_shortcut("Imported images and assets")
            .theme(theme)
            .density(density);
        if let Some(cb) = self.on_click {
            button = button.on_click(move |window, cx| cb(window, cx));
        }
        button
    }
}

impl RenderOnce for AssetsPanel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let row_gap = px(theme.frame.gap(FrameTier::Small));
        let hover_bg = to_hsla(theme.button_hover_bg());
        let hover_border = to_hsla(theme.button.border_hover);
        let selected_bg = to_hsla(theme.button_active_bg());

        let mut tabs = SegmentedControl::new(
            "assets-tabs",
            AssetsTab::ALL
                .into_iter()
                .map(|tab| SegmentedOption::new(tab.label()).tooltip(tab.label()))
                .collect(),
            self.active_tab.index(),
        )
        .fill(true)
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = self.on_tab {
            tabs = tabs.on_select(move |ix, window, cx| cb(AssetsTab::from_index(ix), window, cx));
        }

        let mut close = Button::close()
            .id("assets-object-close")
            .small()
            .tooltip("Close")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_close {
            close = close.on_click(move |window, cx| cb(window, cx));
        }

        let mut details = Frame::medium()
            .transparent()
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        Text::new("Object Info")
                            .sm()
                            .semibold()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(close),
            );
        if !self.object_rows.is_empty() {
            let mut name_editor = self.object_name_editor;
            details = details.child(div().w_full().flex().flex_col().gap(row_gap).children(
                self.object_rows.into_iter().map(|(label, value)| {
                    let value_el = if label.as_ref() == "Name"
                        && let Some(editor) = name_editor.take()
                    {
                        editor
                    } else {
                        Text::new(value)
                            .xs()
                            .primary()
                            .truncate()
                            .theme(theme.clone())
                            .into_any_element()
                    };
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(row_gap)
                        .child(Text::new(label).xs().muted().nowrap().theme(theme.clone()))
                        .child(div().flex_1().min_w_0().child(value_el))
                }),
            ));
        }
        if !self.object_tags.is_empty() {
            details = details.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(row_gap)
                    .children(self.object_tags.into_iter().map(|tag| {
                        Badge::new(tag)
                            .mono()
                            .theme(theme.clone())
                            .density(density)
                    })),
            );
        }

        let body = if let Some(body) = self.body {
            body
        } else if self.active_tab == AssetsTab::Assets && !self.items.is_empty() {
            let on_select = self.on_select;
            Frame::medium()
                .transparent()
                .col()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .children(self.items.into_iter().map(|item| {
                    let selected = self
                        .selected
                        .as_ref()
                        .is_some_and(|id| id.as_ref() == item.id.as_ref());
                    let cb = on_select.clone();
                    let id = item.id.clone();
                    div()
                        .id(SharedString::from(format!("asset-row-{}", item.id)))
                        .w_full()
                        .h(px(sizes.input))
                        .px(px(sizes.inset_x_compact))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(row_gap)
                        .rounded(small_r)
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .when(selected, |el| el.bg(selected_bg))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg).border_color(hover_border))
                        .when_some(cb, |el, f| {
                            el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                f(id.clone(), window, cx);
                            })
                        })
                        .child(
                            Icon::new(item.icon.clone())
                                .size(px(sizes.icon_small))
                                .color(theme.text.secondary)
                                .theme(theme.clone()),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Text::new(item.label.clone())
                                    .xs()
                                    .color(if selected {
                                        theme.button.active_fg
                                    } else {
                                        theme.text.primary
                                    })
                                    .truncate()
                                    .theme(theme.clone()),
                            ),
                        )
                }))
                .into_any_element()
        } else {
            div()
                .h(px(sizes.bar * 2.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Text::new(self.active_tab.empty_label())
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                )
                .into_any_element()
        };

        let body_slot = if self.content_scroll {
            let body_scroll = window
                .use_keyed_state(
                    SharedString::from("assets-panel-body-scroll"),
                    cx,
                    |_, _| ScrollHandle::new(),
                )
                .read(cx)
                .clone();
            div()
                .relative()
                .w_full()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("assets-panel-body")
                        .size_full()
                        .pr(px(sizes.scrollbar + 4.0))
                        .overflow_y_scroll()
                        .track_scroll(&body_scroll)
                        .on_scroll(|_, window, cx| {
                            cx.stop_propagation();
                            window.refresh();
                        })
                        .child(body),
                )
                .child(
                    gpui_duckx_primitives::ScrollEdgeFade::vertical(&body_scroll)
                        .surface(SurfaceKind::Panel)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Scrollbar::vertical("assets-panel-body-scrollbar", &body_scroll)
                        .theme(theme.clone())
                        .density(density),
                )
                .into_any_element()
        } else {
            div()
                .id("assets-panel-body")
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(body)
                .into_any_element()
        };

        let mut shell = div()
            .id("assets-panel")
            .w(px(self.width))
            .flex()
            .flex_col()
            .min_h_0()
            .p(px(layout::CHROME_GAP))
            .gap(px(layout::CHROME_GAP))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        shell = match self.height {
            Some(height) => shell.h(height),
            None => shell.h_full(),
        };

        shell
            .child(
                div().w_full().flex_shrink_0().child(
                    Frame::dock()
                        .fill_width()
                        .theme(theme.clone())
                        .density(density)
                        .child(details),
                ),
            )
            .child(
                div().w_full().flex_1().min_h_0().child(
                    Frame::dock()
                        .fill_width()
                        .fill_height()
                        .min_h_0()
                        .overflow_hidden()
                        .theme(theme.clone())
                        .density(density)
                        .child(tabs)
                        .when_some(self.header_extension, |el, ext| {
                            el.child(div().w_full().flex_shrink_0().child(ext))
                        })
                        .child(body_slot),
                ),
            )
    }
}

/// Find modal (`360 × 132`, DESIGN.md §9.2).
#[derive(IntoElement)]
pub struct FindModal {
    query: SharedString,
    focus_handle: Option<FocusHandle>,
    current_match: usize,
    total_matches: usize,
    geometry: Option<ModalGeometry>,
    draggable: bool,
    resizable: bool,
    on_query: Option<StringCallback>,
    on_prev: Option<ActionCallback>,
    on_next: Option<ActionCallback>,
    on_geometry_change: Option<GeometryCallback>,
    on_close: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl FindModal {
    pub fn default_geometry(viewport: Size<Pixels>) -> ModalGeometry {
        let (w, h) = layout::FIND_MODAL;
        ModalGeometry::centered(viewport, size(px(w), px(h)), size(px(320.0), px(124.0)))
    }

    pub fn new(query: impl Into<SharedString>, current_match: usize, total_matches: usize) -> Self {
        Self {
            query: query.into(),
            focus_handle: None,
            current_match,
            total_matches,
            geometry: None,
            draggable: true,
            resizable: true,
            on_query: None,
            on_prev: None,
            on_next: None,
            on_geometry_change: None,
            on_close: None,
            theme: None,
            density: None,
        }
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn floating(mut self, geometry: ModalGeometry) -> Self {
        self.geometry = Some(geometry);
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn on_query(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_query = Some(Rc::new(cb));
        self
    }

    pub fn on_prev(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_prev = Some(Rc::new(cb));
        self
    }

    pub fn on_next(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_next = Some(Rc::new(cb));
        self
    }

    pub fn on_geometry_change(
        mut self,
        cb: impl Fn(ModalGeometry, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_geometry_change = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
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

impl RenderOnce for FindModal {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let (w, h) = layout::FIND_MODAL;

        let mut input = TextInput::new("find-modal-input", self.query)
            .icon("search")
            .placeholder("Find text objects…")
            .clearable(true)
            .theme(theme.clone())
            .density(density);
        if let Some(fh) = self.focus_handle {
            input = input.focus_handle(fh);
        }
        if let Some(cb) = self.on_query {
            input = input.on_change(move |s, w, cx| cb(s, w, cx));
        }

        let count_label = if self.total_matches == 0 {
            "0 matches".to_string()
        } else {
            format!("{} / {}", self.current_match, self.total_matches)
        };

        let mut prev_btn = Button::icon_square("chevron-up")
            .id("find-prev")
            .compact()
            .tooltip("Previous")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_prev {
            prev_btn = prev_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut next_btn = Button::icon_square("chevron-down")
            .id("find-next")
            .compact()
            .tooltip("Next")
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_next {
            next_btn = next_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut modal = Modal::new("Find")
            .id("find-modal")
            .icon("search")
            .compact_header(true)
            .title_action(
                Text::new(count_label)
                    .sm()
                    .mono()
                    .muted()
                    .nowrap()
                    .theme(theme.clone()),
            )
            .title_action(prev_btn)
            .title_action(next_btn)
            .theme(theme.clone())
            .density(density)
            .child(
                Frame::medium()
                    .transparent()
                    .fill_width()
                    .theme(theme)
                    .density(density)
                    .child(input),
            );

        if let Some(cb) = self.on_close {
            modal = modal.on_close(move |w, cx| cb(w, cx));
        }
        if let Some(geom) = self.geometry {
            modal = modal
                .floating(geom)
                .draggable(self.draggable)
                .resizable(self.resizable);
            if let Some(cb) = self.on_geometry_change {
                modal = modal.on_geometry_change(move |g, w, cx| cb(g, w, cx));
            }
        } else {
            modal = modal.width(px(w)).height(px(h));
        }
        modal
    }
}

/// One row in [`NewDocumentModal`]'s recent files list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentDocumentEntry {
    pub id: SharedString,
    pub name: SharedString,
    pub detail: SharedString,
    pub missing: bool,
    /// Optional chip drawn on the row, such as `"Recovery"`. Ignored when [`Self::missing`] is set.
    pub badge: Option<SharedString>,
}

impl RecentDocumentEntry {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: detail.into(),
            missing: false,
            badge: None,
        }
    }

    pub fn missing(mut self, missing: bool) -> Self {
        self.missing = missing;
        self
    }

    pub fn badge(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.badge = if label.is_empty() { None } else { Some(label) };
        self
    }
}

/// Modal prompting to start a new blank document or reopen a recent `.duckx` file (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct NewDocumentModal {
    recent: Vec<RecentDocumentEntry>,
    width: Pixels,
    backdrop: bool,
    scroll_handle: Option<ScrollHandle>,
    on_new: Option<ActionCallback>,
    on_new_window: Option<ActionCallback>,
    on_open_recent: Option<SharedStringCallback>,
    on_open_recent_in_new_window: Option<SharedStringCallback>,
    on_close: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl NewDocumentModal {
    pub fn new() -> Self {
        Self {
            recent: Vec::new(),
            width: px(520.0),
            backdrop: true,
            scroll_handle: None,
            on_new: None,
            on_new_window: None,
            on_open_recent: None,
            on_open_recent_in_new_window: None,
            on_close: None,
            theme: None,
            density: None,
        }
    }

    pub fn recent(mut self, entries: impl IntoIterator<Item = RecentDocumentEntry>) -> Self {
        self.recent = entries.into_iter().collect();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn backdrop(mut self, show: bool) -> Self {
        self.backdrop = show;
        self
    }

    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    pub fn on_new(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new = Some(Rc::new(cb));
        self
    }

    pub fn on_new_window(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new_window = Some(Rc::new(cb));
        self
    }

    pub fn on_open_recent(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent = Some(Rc::new(cb));
        self
    }

    pub fn on_open_recent_in_new_window(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent_in_new_window = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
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

impl Default for NewDocumentModal {
    fn default() -> Self {
        Self::new()
    }
}

struct RecentDocsSpec<'a> {
    scroll_id: &'static str,
    row_id_prefix: &'static str,
    heading: &'static str,
    empty_text: &'static str,
    recent: Vec<RecentDocumentEntry>,
    scroll_handle: Option<ScrollHandle>,
    on_open_recent: Option<SharedStringCallback>,
    on_open_recent_in_new_window: Option<SharedStringCallback>,
    theme: &'a Theme,
    density: Density,
}

fn render_recent_documents_body(
    spec: RecentDocsSpec<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RecentDocsSpec {
        scroll_id,
        row_id_prefix,
        heading,
        empty_text,
        recent,
        scroll_handle,
        on_open_recent,
        on_open_recent_in_new_window,
        theme,
        density,
    } = spec;
    let sizes = density.sizes();
    let small_r = px(theme.frame.radius(FrameTier::Small));
    let row_gap = px(theme.frame.gap(FrameTier::Small));
    let row_pad_y = px(theme.frame.gap(FrameTier::Medium));
    let hover_bg = to_hsla(theme.button_hover_bg());
    let border_color = to_hsla(theme.border);

    if recent.is_empty() {
        return Frame::medium()
            .surface(SurfaceKind::Field)
            .bordered(true)
            .fill_width()
            .theme(theme.clone())
            .density(density)
            .child(Text::new(empty_text).sm().secondary().theme(theme.clone()))
            .into_any_element();
    }

    let handle = scroll_handle.unwrap_or_else(|| {
        window
            .use_keyed_state(
                SharedString::from(format!("{scroll_id}-handle")),
                cx,
                |_, _| ScrollHandle::new(),
            )
            .read(cx)
            .clone()
    });
    let mut list_scroll = div()
        .id(scroll_id)
        .w_full()
        .max_h(px(220.0))
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&handle)
        .on_scroll(|_, window, cx| {
            cx.stop_propagation();
            window.refresh();
        })
        .flex()
        .flex_col();
    list_scroll = list_scroll.children(recent.into_iter().enumerate().map(|(ix, entry)| {
        let missing = entry.missing;
        let id = entry.id;
        let cb = on_open_recent.clone();
        let cb_new_win = on_open_recent_in_new_window.clone();

        let mut header = Row::new()
            .fill()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .child(
                div().flex_1().min_w_0().child(
                    Text::new(entry.name)
                        .sm()
                        .medium()
                        .color(if missing {
                            theme.text.muted
                        } else {
                            theme.text.primary
                        })
                        .truncate()
                        .theme(theme.clone()),
                ),
            );
        if missing {
            header = header.child(
                Badge::new("Missing")
                    .color(theme.text.muted)
                    .theme(theme.clone())
                    .density(density),
            );
        } else if let Some(badge) = entry.badge {
            header = header.child(
                Badge::new(badge)
                    .color(theme.status.info)
                    .theme(theme.clone())
                    .density(density),
            );
        }

        let mut row = div()
            .id(SharedString::from(format!("{row_id_prefix}-{ix}")))
            .w_full()
            .px(px(sizes.inset_x))
            .py(row_pad_y)
            .rounded(small_r)
            .flex()
            .flex_col()
            .gap(row_gap)
            .when(ix > 0, |el| el.border_t_1().border_color(border_color))
            .child(header)
            .child(
                div().w_full().min_w_0().child(
                    Text::new(entry.detail)
                        .xs()
                        .color(if missing {
                            theme.text.muted
                        } else {
                            theme.text.secondary
                        })
                        .truncate()
                        .theme(theme.clone()),
                ),
            );

        if !missing {
            row = row.cursor_pointer().hover(move |style| style.bg(hover_bg));
            if let Some(cb_new_win_mid) = cb_new_win.clone() {
                let mid_id = id.clone();
                row = row.on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_new_win_mid(mid_id.clone(), window, cx);
                });
            }
            if cb.is_some() || cb_new_win.is_some() {
                row = row.on_click(move |ev, window, cx| {
                    let mods = ev.modifiers();
                    if (mods.control || mods.platform)
                        && let Some(ref open_new) = cb_new_win
                    {
                        open_new(id.clone(), window, cx);
                    } else if let Some(ref open_same) = cb {
                        open_same(id.clone(), window, cx);
                    }
                });
            }
        }

        row
    }));

    Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new(heading)
                .xs()
                .semibold()
                .muted()
                .theme(theme.clone()),
        )
        .child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .overflow_hidden()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .overflow_hidden()
                        .child(list_scroll)
                        .child(
                            gpui_duckx_primitives::ScrollEdgeFade::vertical(&handle)
                                .surface(SurfaceKind::Field)
                                .theme(theme.clone())
                                .density(density),
                        ),
                ),
        )
        .into_any_element()
}

impl RenderOnce for NewDocumentModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let body = render_recent_documents_body(
            RecentDocsSpec {
                scroll_id: "new-document-recent-scroll",
                row_id_prefix: "new-doc-recent",
                heading: "OPEN RECENT",
                empty_text: "No recent files. Start a new blank document or open an existing .duckx file.",
                recent: self.recent,
                scroll_handle: self.scroll_handle,
                on_open_recent: self.on_open_recent,
                on_open_recent_in_new_window: self.on_open_recent_in_new_window,
                theme: &theme,
                density,
            },
            window,
            cx,
        );

        let mut cancel_btn = Button::new("Cancel")
            .id("new-doc-cancel")
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = self.on_close {
            let f = cb.clone();
            cancel_btn = cancel_btn.on_click(move |w, cx| f(w, cx));
        }

        let new_window_btn = self.on_new_window.map(|cb| {
            Button::new("New Window")
                .id("new-doc-new-window")
                .icon("app-window")
                .theme(theme.clone())
                .density(density)
                .on_click(move |w, cx| cb(w, cx))
        });

        let mut new_btn = Button::new("New")
            .id("new-doc-confirm")
            .primary()
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_new {
            new_btn = new_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut modal = Modal::new("New Document")
            .id("new-document-modal")
            .icon("file")
            .width(self.width)
            .theme(theme.clone())
            .density(density)
            .child(body)
            .action(cancel_btn);
        if let Some(btn) = new_window_btn {
            modal = modal.action(btn);
        }
        modal = modal.action(new_btn);

        if let Some(ref cb) = self.on_close {
            let f = cb.clone();
            modal = modal.on_close(move |w, cx| f(w, cx));
        }

        if !self.backdrop {
            return modal.into_any_element();
        }

        ModalBackdrop::new("new-document-backdrop")
            .on_dismiss_rc(self.on_close)
            .theme(theme)
            .child(modal)
            .into_any_element()
    }
}

/// Modal prompting to reopen a recent `.duckx` file or browse from disk (`DESIGN.md` §9.2).
#[derive(IntoElement)]
pub struct OpenDocumentModal {
    recent: Vec<RecentDocumentEntry>,
    width: Pixels,
    backdrop: bool,
    scroll_handle: Option<ScrollHandle>,
    recovery_count: usize,
    on_open_disk: Option<ActionCallback>,
    on_open_recovery: Option<ActionCallback>,
    on_open_recent: Option<SharedStringCallback>,
    on_open_recent_in_new_window: Option<SharedStringCallback>,
    on_close: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl OpenDocumentModal {
    pub fn new() -> Self {
        Self {
            recent: Vec::new(),
            width: px(520.0),
            backdrop: true,
            scroll_handle: None,
            recovery_count: 0,
            on_open_disk: None,
            on_open_recovery: None,
            on_open_recent: None,
            on_open_recent_in_new_window: None,
            on_close: None,
            theme: None,
            density: None,
        }
    }

    pub fn recent(mut self, entries: impl IntoIterator<Item = RecentDocumentEntry>) -> Self {
        self.recent = entries.into_iter().collect();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn backdrop(mut self, show: bool) -> Self {
        self.backdrop = show;
        self
    }

    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    pub fn recovery_count(mut self, count: usize) -> Self {
        self.recovery_count = count;
        self
    }

    pub fn on_open_disk(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_disk = Some(Rc::new(cb));
        self
    }

    pub fn on_open_recovery(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open_recovery = Some(Rc::new(cb));
        self
    }

    pub fn on_open_recent(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent = Some(Rc::new(cb));
        self
    }

    pub fn on_open_recent_in_new_window(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_recent_in_new_window = Some(Rc::new(cb));
        self
    }

    pub fn on_close(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(cb));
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

impl Default for OpenDocumentModal {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for OpenDocumentModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let body = render_recent_documents_body(
            RecentDocsSpec {
                scroll_id: "open-document-recent-scroll",
                row_id_prefix: "open-doc-recent",
                heading: "RECENT FILES",
                empty_text: "No recent files. Open an existing .duckx file from disk.",
                recent: self.recent,
                scroll_handle: self.scroll_handle,
                on_open_recent: self.on_open_recent,
                on_open_recent_in_new_window: self.on_open_recent_in_new_window,
                theme: &theme,
                density,
            },
            window,
            cx,
        );

        let mut cancel_btn = Button::new("Cancel")
            .id("open-doc-cancel")
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = self.on_close {
            let f = cb.clone();
            cancel_btn = cancel_btn.on_click(move |w, cx| f(w, cx));
        }

        let recovery_btn = (self.recovery_count > 0)
            .then_some(self.on_open_recovery)
            .flatten()
            .map(|cb| {
                Button::new(format!("Recovery ({})", self.recovery_count))
                    .id("open-doc-recovery")
                    .icon("history")
                    .theme(theme.clone())
                    .density(density)
                    .on_click(move |w, cx| cb(w, cx))
            });

        let mut disk_btn = Button::new("Open from Disk")
            .id("open-doc-disk")
            .primary()
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_open_disk {
            disk_btn = disk_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut modal = Modal::new("Open File")
            .id("open-document-modal")
            .icon("folder")
            .width(self.width)
            .theme(theme.clone())
            .density(density)
            .child(body)
            .action(cancel_btn);
        if let Some(btn) = recovery_btn {
            modal = modal.action(btn);
        }
        modal = modal.action(disk_btn);

        if let Some(ref cb) = self.on_close {
            let f = cb.clone();
            modal = modal.on_close(move |w, cx| f(w, cx));
        }

        if !self.backdrop {
            return modal.into_any_element();
        }

        ModalBackdrop::new("open-document-backdrop")
            .on_dismiss_rc(self.on_close)
            .theme(theme)
            .child(modal)
            .into_any_element()
    }
}

/// One orphaned recovery snapshot entry displayed inside [`RecoveryModal`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryModalEntry {
    pub id: SharedString,
    pub name: SharedString,
    pub detail: SharedString,
    pub timestamp: Option<SharedString>,
}

impl RecoveryModalEntry {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: detail.into(),
            timestamp: None,
        }
    }

    pub fn timestamp(mut self, timestamp: impl Into<SharedString>) -> Self {
        self.timestamp = Some(timestamp.into());
        self
    }
}

/// Modal displayed when multiple crashed windows have pending autosave recovery snapshots.
#[derive(IntoElement)]
pub struct RecoveryModal {
    entries: Vec<RecoveryModalEntry>,
    recover_label: SharedString,
    recover_all_label: SharedString,
    width: Pixels,
    backdrop: bool,
    scroll_handle: Option<ScrollHandle>,
    on_recover_one: Option<SharedStringCallback>,
    on_discard_one: Option<SharedStringCallback>,
    on_recover_all: Option<ActionCallback>,
    on_discard_all: Option<ActionCallback>,
    on_later: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl RecoveryModal {
    pub fn new(entries: impl IntoIterator<Item = RecoveryModalEntry>) -> Self {
        Self {
            entries: entries.into_iter().collect(),
            recover_label: "Recover".into(),
            recover_all_label: "Recover All".into(),
            width: px(560.0),
            backdrop: true,
            scroll_handle: None,
            on_recover_one: None,
            on_discard_one: None,
            on_recover_all: None,
            on_discard_all: None,
            on_later: None,
            theme: None,
            density: None,
        }
    }

    pub fn recover_label(mut self, label: impl Into<SharedString>) -> Self {
        self.recover_label = label.into();
        self
    }

    pub fn recover_all_label(mut self, label: impl Into<SharedString>) -> Self {
        self.recover_all_label = label.into();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn backdrop(mut self, show: bool) -> Self {
        self.backdrop = show;
        self
    }

    pub fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.scroll_handle = Some(handle);
        self
    }

    pub fn on_recover_one(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_recover_one = Some(Rc::new(cb));
        self
    }

    pub fn on_discard_one(
        mut self,
        cb: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_discard_one = Some(Rc::new(cb));
        self
    }

    pub fn on_recover_all(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_recover_all = Some(Rc::new(cb));
        self
    }

    pub fn on_discard_all(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_discard_all = Some(Rc::new(cb));
        self
    }

    pub fn on_later(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_later = Some(Rc::new(cb));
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

impl RenderOnce for RecoveryModal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let small_r = px(theme.frame.radius(FrameTier::Small));
        let row_gap = px(theme.frame.gap(FrameTier::Small));
        let row_pad_y = px(theme.frame.gap(FrameTier::Medium));
        let border_color = to_hsla(theme.border);

        let handle = self.scroll_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(
                    SharedString::from("recovery-modal-scroll-handle"),
                    cx,
                    |_, _| ScrollHandle::new(),
                )
                .read(cx)
                .clone()
        });

        let mut list_scroll = div()
            .id("recovery-modal-scroll")
            .w_full()
            .max_h(px(280.0))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll(|_, window, cx| {
                cx.stop_propagation();
                window.refresh();
            })
            .flex()
            .flex_col();

        let is_single = self.entries.len() == 1;
        let recover_label = self.recover_label;
        let on_recover_one = self.on_recover_one;
        let on_discard_one = self.on_discard_one;

        list_scroll = list_scroll.children(self.entries.into_iter().enumerate().map(|(ix, entry)| {
            let id_recover = entry.id.clone();
            let id_discard = entry.id;
            let cb_recover = on_recover_one.clone();
            let cb_discard = on_discard_one.clone();

            let mut title_row = Row::new()
                .gap_small()
                .align_center(true)
                .theme(theme.clone())
                .child(
                    div().flex_1().min_w_0().child(
                        Text::new(entry.name)
                            .sm()
                            .medium()
                            .primary()
                            .truncate()
                            .theme(theme.clone()),
                    ),
                );
            if let Some(ts) = entry.timestamp {
                title_row = title_row.child(
                    Badge::new(ts)
                        .color(theme.status.info)
                        .theme(theme.clone())
                        .density(density),
                );
            }

            let info_col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(row_gap)
                .child(title_row)
                .child(
                    div().w_full().min_w_0().child(
                        Text::new(entry.detail)
                            .xs()
                            .secondary()
                            .truncate()
                            .theme(theme.clone()),
                    ),
                );

            let mut recover_btn = Button::new(recover_label.clone())
                .id(SharedString::from(format!("recovery-row-recover-{ix}")))
                .small()
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = cb_recover {
                recover_btn = recover_btn.on_click(move |w, cx| cb(id_recover.clone(), w, cx));
            }

            let mut discard_btn = Button::icon_square("trash")
                .id(SharedString::from(format!("recovery-row-discard-{ix}")))
                .small()
                .danger(true)
                .tooltip("Discard")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = cb_discard {
                discard_btn = discard_btn.on_click(move |w, cx| cb(id_discard.clone(), w, cx));
            }

            div()
                .id(SharedString::from(format!("recovery-modal-row-{ix}")))
                .w_full()
                .px(px(sizes.inset_x))
                .py(row_pad_y)
                .rounded(small_r)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Large)))
                .when(ix > 0, |el| el.border_t_1().border_color(border_color))
                .child(info_col)
                .child(
                    Row::new()
                        .gap_small()
                        .align_center(true)
                        .theme(theme.clone())
                        .child(recover_btn)
                        .child(discard_btn),
                )
        }));

        let body = Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new(
                    "Duckx Canvas found autosaved work from windows that closed unexpectedly.",
                )
                .sm()
                .secondary()
                .theme(theme.clone()),
            )
            .child(
                Frame::medium()
                    .surface(SurfaceKind::Field)
                    .bordered(true)
                    .overflow_hidden()
                    .fill_width()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .overflow_hidden()
                            .child(list_scroll)
                            .child(
                                gpui_duckx_primitives::ScrollEdgeFade::vertical(&handle)
                                    .surface(SurfaceKind::Field)
                                    .theme(theme.clone())
                                    .density(density),
                            ),
                    ),
            );

        let mut discard_all_btn = Button::new(if is_single { "Discard" } else { "Discard All" })
            .id("recovery-discard-all")
            .danger(true)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_discard_all {
            discard_all_btn = discard_all_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut later_btn = Button::new("Later")
            .id("recovery-later")
            .theme(theme.clone())
            .density(density);
        if let Some(ref cb) = self.on_later {
            let f = cb.clone();
            later_btn = later_btn.on_click(move |w, cx| f(w, cx));
        }

        let mut recover_all_btn = Button::new(self.recover_all_label)
            .id("recovery-recover-all")
            .primary()
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = self.on_recover_all {
            recover_all_btn = recover_all_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut modal = Modal::new("Recover Unsaved Work")
            .id("recovery-modal")
            .icon("history")
            .width(self.width)
            .theme(theme.clone())
            .density(density)
            .child(body)
            .action(discard_all_btn)
            .action(later_btn)
            .action(recover_all_btn);

        if let Some(ref cb) = self.on_later {
            let f = cb.clone();
            modal = modal.on_close(move |w, cx| f(w, cx));
        }

        if !self.backdrop {
            return modal.into_any_element();
        }

        ModalBackdrop::new("recovery-modal-backdrop")
            .on_dismiss_rc(self.on_later)
            .theme(theme)
            .child(modal)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, size};

    use super::{SettingsModal, SettingsTab, settings_uses_compact_tabs};

    #[test]
    fn settings_default_geometry_uses_600px_width() {
        let geom = SettingsModal::default_geometry(size(px(1280.0), px(800.0)));
        assert_eq!(geom.size.width, px(600.0));
    }

    #[test]
    fn settings_tabs_order_and_labels() {
        assert_eq!(SettingsTab::default(), SettingsTab::General);
        assert_eq!(
            SettingsTab::ALL,
            [
                SettingsTab::General,
                SettingsTab::Appearance,
                SettingsTab::Ai,
                SettingsTab::Addons,
                SettingsTab::Shortcuts,
                SettingsTab::About,
            ]
        );
        let labels: Vec<&str> = SettingsTab::ALL.iter().map(|t| t.label()).collect();
        assert_eq!(
            labels,
            ["General", "Appearance", "AI", "Add-ons", "Shortcuts", "About"]
        );
    }

    #[test]
    fn settings_compact_tabs_activate_only_below_threshold() {
        assert!(settings_uses_compact_tabs(px(440.0)));
        assert!(settings_uses_compact_tabs(px(559.0)));
        assert!(!settings_uses_compact_tabs(px(560.0)));
        assert!(!settings_uses_compact_tabs(px(880.0)));
    }
}
