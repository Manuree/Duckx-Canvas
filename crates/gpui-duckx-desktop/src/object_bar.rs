//! Context-aware floating ObjectBar (`Medium` shell → transparent `Small` groups → compact `Small` controls,
//! internal horizontal scroll, and pinned trailing slot, `DESIGN.md` §2, §9.2).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ElementId, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window, div, px,
};
use gpui_duckx_primitives::{
    Badge, Button, ColorPicker, Divider, Frame, NumberInput, Slider, SurfaceKind, Text,
    resolve_theme,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, Theme};

use crate::nodes::DrivenBadge;

#[derive(Clone, Debug)]
pub struct ObjectBarProps {
    pub object_kind: SharedString,
    pub object_icon: SharedString,
    pub fill: Color,
    pub fill_picker_open: bool,
    pub stroke: Color,
    pub stroke_picker_open: bool,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub opacity: f32,
    pub fill_driven_by: Option<SharedString>,
    pub stroke_driven_by: Option<SharedString>,
    pub radius_driven_by: Option<SharedString>,
    pub dimensions: Option<(f32, f32)>,
    pub zoom: Option<f32>,
}

impl Default for ObjectBarProps {
    fn default() -> Self {
        Self {
            object_kind: "Rectangle".into(),
            object_icon: "square".into(),
            fill: Color::hex(0xf7995e),
            fill_picker_open: false,
            stroke: Color::hex(0x40434c),
            stroke_picker_open: false,
            stroke_width: 2.0,
            corner_radius: 12.0,
            opacity: 1.0,
            fill_driven_by: None,
            stroke_driven_by: None,
            radius_driven_by: None,
            dimensions: Some((240.0, 136.0)),
            zoom: Some(1.0),
        }
    }
}

type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type ColorCallback = Rc<dyn Fn(Color, &mut Window, &mut App)>;
type FloatCallback = Rc<dyn Fn(f32, &mut Window, &mut App)>;

enum BarSection {
    Group(AnyElement),
    Items(Vec<AnyElement>),
}

/// Floating contextual property bar for the active canvas object (`DESIGN.md` §2, §9.2).
///
/// Supports both:
/// - [`ObjectBar::new(ObjectBarProps)`] for the shape/object preset controls (Kind, Fill, Stroke,
///   Width, Radius, Dimensions, Opacity, Connect/Duplicate/Delete, and pinned Zoom reset).
/// - [`ObjectBar::empty()`] for arbitrary composable canvas object toolbars (Text, Image, Path,
///   empty-selection Zoom-only bar) via `.group(...)`, `.group_items(...)`, `.child(...)`, and `.trailing(...)`.
#[derive(IntoElement)]
pub struct ObjectBar {
    id: ElementId,
    props: Option<ObjectBarProps>,
    sections: Vec<BarSection>,
    trailing: Option<AnyElement>,
    max_width: Option<Pixels>,
    on_toggle_fill_picker: Option<ActionCallback>,
    on_close_fill_picker: Option<ActionCallback>,
    on_fill_change: Option<ColorCallback>,
    on_toggle_stroke_picker: Option<ActionCallback>,
    on_close_stroke_picker: Option<ActionCallback>,
    on_stroke_change: Option<ColorCallback>,
    on_stroke_width: Option<FloatCallback>,
    on_corner_radius: Option<FloatCallback>,
    on_opacity: Option<FloatCallback>,
    on_connect_output: Option<ActionCallback>,
    on_duplicate: Option<ActionCallback>,
    on_delete: Option<ActionCallback>,
    on_zoom_reset: Option<ActionCallback>,
    theme: Option<Theme>,
    density: Option<Density>,
}

impl ObjectBar {
    /// Creates an empty composable `ObjectBar` ready for custom `.group(...)`, `.child(...)`,
    /// and `.trailing(...)` content.
    pub fn empty() -> Self {
        Self {
            id: ElementId::Name("object-bar-scroll".into()),
            props: None,
            sections: Vec::new(),
            trailing: None,
            max_width: None,
            on_toggle_fill_picker: None,
            on_close_fill_picker: None,
            on_fill_change: None,
            on_toggle_stroke_picker: None,
            on_close_stroke_picker: None,
            on_stroke_change: None,
            on_stroke_width: None,
            on_corner_radius: None,
            on_opacity: None,
            on_connect_output: None,
            on_duplicate: None,
            on_delete: None,
            on_zoom_reset: None,
            theme: None,
            density: None,
        }
    }

    /// Creates a preset `ObjectBar` populated from [`ObjectBarProps`].
    pub fn new(props: ObjectBarProps) -> Self {
        Self {
            props: Some(props),
            ..Self::empty()
        }
    }

    /// Sets the stateful element ID used by the internal horizontal scroll strip.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Appends a pre-built section group (transparent `Frame::small()` row) separated by a vertical divider.
    pub fn group(mut self, group: impl IntoElement) -> Self {
        self.sections
            .push(BarSection::Group(group.into_any_element()));
        self
    }

    /// Appends a list of Small controls wrapped in a transparent `Frame::small()` group.
    pub fn group_items<I>(mut self, items: I) -> Self
    where
        I: IntoIterator,
        I::Item: IntoElement,
    {
        let vec: Vec<AnyElement> = items
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect();
        if !vec.is_empty() {
            self.sections.push(BarSection::Items(vec));
        }
        self
    }

    /// Appends a Small control into the trailing composable transparent `Frame::small()` group.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        let el = child.into_any_element();
        if let Some(BarSection::Items(items)) = self.sections.last_mut() {
            items.push(el);
        } else {
            self.sections.push(BarSection::Items(vec![el]));
        }
        self
    }

    /// Conditionally appends a Small control via [`ObjectBar::child`].
    pub fn optional_child(self, child: Option<impl IntoElement>) -> Self {
        match child {
            Some(el) => self.child(el),
            None => self,
        }
    }

    /// Sets a pinned right-hand trailing control (e.g. Zoom pill) that stays visible when scrolling.
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    /// Caps the overall floating bar width so the main strip scrolls horizontally without clipping
    /// the pinned trailing slot.
    pub fn max_width(mut self, max_width: Pixels) -> Self {
        self.max_width = Some(max_width);
        self
    }

    pub fn on_toggle_fill_picker(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_fill_picker = Some(Rc::new(cb));
        self
    }

    pub fn on_close_fill_picker(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close_fill_picker = Some(Rc::new(cb));
        self
    }

    pub fn on_fill_change(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_fill_change = Some(Rc::new(cb));
        self
    }

    pub fn on_toggle_stroke_picker(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_stroke_picker = Some(Rc::new(cb));
        self
    }

    pub fn on_close_stroke_picker(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close_stroke_picker = Some(Rc::new(cb));
        self
    }

    pub fn on_stroke_change(mut self, cb: impl Fn(Color, &mut Window, &mut App) + 'static) -> Self {
        self.on_stroke_change = Some(Rc::new(cb));
        self
    }

    pub fn on_stroke_width(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_stroke_width = Some(Rc::new(cb));
        self
    }

    pub fn on_corner_radius(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_corner_radius = Some(Rc::new(cb));
        self
    }

    pub fn on_opacity(mut self, cb: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_opacity = Some(Rc::new(cb));
        self
    }

    pub fn on_connect_output(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_connect_output = Some(Rc::new(cb));
        self
    }

    pub fn on_duplicate(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_duplicate = Some(Rc::new(cb));
        self
    }

    pub fn on_delete(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_delete = Some(Rc::new(cb));
        self
    }

    pub fn on_zoom_reset(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_zoom_reset = Some(Rc::new(cb));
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

impl RenderOnce for ObjectBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let mut main_groups: Vec<AnyElement> = Vec::new();
        let mut preset_zoom: Option<f32> = None;

        if let Some(props) = self.props {
            preset_zoom = props.zoom;

            let kind_group = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(
                    Badge::new(props.object_kind)
                        .icon(props.object_icon)
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                );
            main_groups.push(kind_group.into_any_element());

            let mut color_group = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density);

            if let Some(driver) = props.fill_driven_by {
                color_group = color_group.child(
                    DrivenBadge::new(format!("Fill ← {driver}"))
                        .theme(theme.clone())
                        .density(density),
                );
            } else {
                let mut fill_picker = ColorPicker::new("objbar-fill", props.fill)
                    .compact()
                    .label("Fill")
                    .open(props.fill_picker_open)
                    .theme(theme.clone())
                    .density(density);
                if let Some(cb) = self.on_toggle_fill_picker {
                    fill_picker = fill_picker.on_toggle_open(move |w, cx| cb(w, cx));
                }
                if let Some(cb) = self.on_close_fill_picker {
                    fill_picker = fill_picker.on_close(move |w, cx| cb(w, cx));
                }
                if let Some(cb) = self.on_fill_change {
                    fill_picker = fill_picker.on_change(move |c, w, cx| cb(c, w, cx));
                }
                color_group = color_group.child(fill_picker);
            }

            if let Some(driver) = props.stroke_driven_by {
                color_group = color_group.child(
                    DrivenBadge::new(format!("Stroke ← {driver}"))
                        .theme(theme.clone())
                        .density(density),
                );
            } else {
                let mut stroke_picker = ColorPicker::new("objbar-stroke", props.stroke)
                    .compact()
                    .label("Stroke")
                    .open(props.stroke_picker_open)
                    .theme(theme.clone())
                    .density(density);
                if let Some(cb) = self.on_toggle_stroke_picker {
                    stroke_picker = stroke_picker.on_toggle_open(move |w, cx| cb(w, cx));
                }
                if let Some(cb) = self.on_close_stroke_picker {
                    stroke_picker = stroke_picker.on_close(move |w, cx| cb(w, cx));
                }
                if let Some(cb) = self.on_stroke_change {
                    stroke_picker = stroke_picker.on_change(move |c, w, cx| cb(c, w, cx));
                }
                color_group = color_group.child(stroke_picker);
            }
            main_groups.push(color_group.into_any_element());

            let mut stroke_num =
                NumberInput::new("objbar-stroke-w", props.stroke_width, 0.0..=32.0)
                    .compact()
                    .label("W")
                    .step(0.5)
                    .precision(1)
                    .width(px(88.0))
                    .theme(theme.clone())
                    .density(density);
            if let Some(cb) = self.on_stroke_width {
                stroke_num = stroke_num.on_change(move |v, w, cx| cb(v, w, cx));
            }

            let mut radius_num =
                NumberInput::new("objbar-radius", props.corner_radius, 0.0..=120.0)
                    .compact()
                    .label("R")
                    .step(1.0)
                    .precision(0)
                    .width(px(84.0))
                    .driven(props.radius_driven_by.is_some())
                    .theme(theme.clone())
                    .density(density);
            if let Some(cb) = self.on_corner_radius {
                radius_num = radius_num.on_change(move |v, w, cx| cb(v, w, cx));
            }

            let mut geom_group = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(stroke_num)
                .child(radius_num);

            if let Some(driver) = props.radius_driven_by {
                geom_group = geom_group.child(
                    DrivenBadge::new(driver)
                        .theme(theme.clone())
                        .density(density),
                );
            }
            if let Some((w, h)) = props.dimensions {
                geom_group = geom_group.child(
                    Text::new(format!("{w:.0}×{h:.0}"))
                        .xs()
                        .mono()
                        .secondary()
                        .nowrap()
                        .theme(theme.clone()),
                );
            }
            main_groups.push(geom_group.into_any_element());

            let mut opacity_slider = Slider::new("objbar-opacity", props.opacity, 0.0..=1.0)
                .width(px(84.0))
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_opacity {
                opacity_slider = opacity_slider.on_change(move |v, w, cx| cb(v, w, cx));
            }

            let mut connect_btn = Button::icon_square("plug-connected")
                .id("objbar-connect")
                .small()
                .tooltip("Connect Output…")
                .tooltip_shortcut("K")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_connect_output {
                connect_btn = connect_btn.on_click(move |w, cx| cb(w, cx));
            }

            let mut dup_btn = Button::icon_square("copy")
                .id("objbar-dup")
                .small()
                .tooltip("Duplicate")
                .tooltip_shortcut("Ctrl+D")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_duplicate {
                dup_btn = dup_btn.on_click(move |w, cx| cb(w, cx));
            }

            let mut del_btn = Button::icon_square("trash")
                .id("objbar-del")
                .small()
                .danger(true)
                .tooltip("Delete")
                .tooltip_shortcut("Del")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_delete {
                del_btn = del_btn.on_click(move |w, cx| cb(w, cx));
            }

            let actions_group = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density)
                .child(opacity_slider)
                .child(connect_btn)
                .child(dup_btn)
                .child(del_btn);
            main_groups.push(actions_group.into_any_element());
        }

        for section in self.sections {
            match section {
                BarSection::Group(el) => main_groups.push(el),
                BarSection::Items(items) => {
                    if !items.is_empty() {
                        main_groups.push(
                            Frame::small()
                                .transparent()
                                .row()
                                .align_center()
                                .theme(theme.clone())
                                .density(density)
                                .children(items)
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        let trailing_el: Option<AnyElement> = if let Some(custom_trailing) = self.trailing {
            Some(
                Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(custom_trailing)
                    .into_any_element(),
            )
        } else if let Some(zoom) = preset_zoom {
            let mut zoom_btn = Button::new(format!("{:.0}%", zoom * 100.0))
                .id("objbar-zoom-reset")
                .small()
                .icon("zoom-reset")
                .tooltip("Reset Zoom")
                .tooltip_shortcut("Ctrl+0")
                .theme(theme.clone())
                .density(density);
            if let Some(cb) = self.on_zoom_reset {
                zoom_btn = zoom_btn.on_click(move |w, cx| cb(w, cx));
            }
            Some(
                Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(zoom_btn)
                    .into_any_element(),
            )
        } else {
            None
        };

        let has_main = !main_groups.is_empty();

        let mut bar = Frame::medium()
            .surface(SurfaceKind::Floating)
            .elevation(Elevation::Floating)
            .bordered(true)
            .row()
            .align_center()
            .theme(theme.clone())
            .density(density);
        bar = if let Some(mw) = self.max_width {
            bar.max_width(mw)
        } else {
            bar.max_w_full()
        };

        if has_main {
            let mut scroll_strip = div()
                .id(self.id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .flex_shrink()
                .min_w_0()
                .overflow_x_scroll()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation());

            let last_ix = main_groups.len().saturating_sub(1);
            for (ix, grp) in main_groups.into_iter().enumerate() {
                scroll_strip = scroll_strip.child(div().flex_shrink_0().child(grp));
                if ix < last_ix {
                    scroll_strip = scroll_strip.child(
                        div().flex_shrink_0().child(
                            Divider::vertical()
                                .length(px(sizes.chip))
                                .theme(theme.clone()),
                        ),
                    );
                }
            }
            bar = bar.child(scroll_strip);
        }

        if let Some(trailing) = trailing_el {
            if has_main {
                bar = bar.child(
                    div()
                        .flex_shrink_0()
                        .child(Divider::vertical().length(px(sizes.chip)).theme(theme)),
                );
            }
            bar = bar.child(div().flex_shrink_0().child(trailing));
        }

        div()
            .max_w_full()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(bar)
    }
}
