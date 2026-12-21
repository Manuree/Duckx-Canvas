//! Context-aware floating ObjectBar (`Medium` shell → transparent `Small` groups → compact `Small` controls,
//! internal horizontal scroll, and pinned trailing slot, `DESIGN.md` §2, §9.2).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnimationExt as _, AnyElement, App, AvailableSpace, Bounds, Edges, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, Length, MouseButton, ParentElement, Pixels,
    Point, Position, RenderOnce, SharedString, Size, Style, Styled, Window, div, point, px, size,
};
use gpui_duckx_primitives::{
    Button, ColorPicker, DEFAULT_SLIDE_DISTANCE_PX, Divider, Frame, SlideDirection, Slider,
    SurfaceKind, Text, enter_animation, enter_slide_offset, resolve_theme,
};
use gpui_duckx_theme::{Color, Density, Elevation, FrameTier, MotionDuration, Theme, layout};

use crate::nodes::DrivenBadge;
use crate::object_bar_items::{ObjectBarGroup, ObjectBarItem};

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

/// Placement of a follow-object [`ObjectBar`] relative to its target bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ObjectBarPlacement {
    #[default]
    BottomLeft,
    BottomCenter,
    BottomRight,
    TopLeft,
    TopCenter,
    TopRight,
}

impl ObjectBarPlacement {
    pub const ALL: [ObjectBarPlacement; 6] = [
        ObjectBarPlacement::BottomLeft,
        ObjectBarPlacement::BottomCenter,
        ObjectBarPlacement::BottomRight,
        ObjectBarPlacement::TopLeft,
        ObjectBarPlacement::TopCenter,
        ObjectBarPlacement::TopRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ObjectBarPlacement::BottomLeft => "Bottom Left",
            ObjectBarPlacement::BottomCenter => "Bottom Center",
            ObjectBarPlacement::BottomRight => "Bottom Right",
            ObjectBarPlacement::TopLeft => "Top Left",
            ObjectBarPlacement::TopCenter => "Top Center",
            ObjectBarPlacement::TopRight => "Top Right",
        }
    }

    /// Returns the vertically mirrored placement (`Bottom* <-> Top*`), preserving horizontal alignment.
    pub fn opposite(self) -> Self {
        match self {
            ObjectBarPlacement::BottomLeft => ObjectBarPlacement::TopLeft,
            ObjectBarPlacement::BottomCenter => ObjectBarPlacement::TopCenter,
            ObjectBarPlacement::BottomRight => ObjectBarPlacement::TopRight,
            ObjectBarPlacement::TopLeft => ObjectBarPlacement::BottomLeft,
            ObjectBarPlacement::TopCenter => ObjectBarPlacement::BottomCenter,
            ObjectBarPlacement::TopRight => ObjectBarPlacement::BottomRight,
        }
    }

    pub fn is_bottom(self) -> bool {
        matches!(
            self,
            ObjectBarPlacement::BottomLeft
                | ObjectBarPlacement::BottomCenter
                | ObjectBarPlacement::BottomRight
        )
    }

    pub fn is_top(self) -> bool {
        !self.is_bottom()
    }
}

/// Configuration for anchoring an [`ObjectBar`] near a target object in canvas/stage coordinates
/// while automatically flipping (`BottomLeft` → `TopLeft`) and clamping inside safe viewport bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectBarFollow {
    pub anchor: Bounds<Pixels>,
    pub placement: ObjectBarPlacement,
    pub bottom_gap: Option<Pixels>,
    pub top_gap: Option<Pixels>,
    pub offset: Point<Pixels>,
    pub safe_bounds: Option<Bounds<Pixels>>,
    pub safe_insets: Option<Edges<Pixels>>,
    pub auto_flip: bool,
    pub clamp_to_bounds: bool,
}

impl ObjectBarFollow {
    /// Follows `anchor` (parent/stage-local bounds) with [`ObjectBarPlacement::BottomLeft`],
    /// auto-flip (`Bottom*` → `Top*`), and clamping inside safe bounds enabled.
    pub fn new(anchor: Bounds<Pixels>) -> Self {
        Self {
            anchor,
            placement: ObjectBarPlacement::BottomLeft,
            bottom_gap: None,
            top_gap: None,
            offset: Point::default(),
            safe_bounds: None,
            safe_insets: None,
            auto_flip: true,
            clamp_to_bounds: true,
        }
    }

    pub fn placement(mut self, placement: ObjectBarPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets both `bottom_gap` and `top_gap` to `gap`.
    pub fn gap(mut self, gap: Pixels) -> Self {
        self.bottom_gap = Some(gap);
        self.top_gap = Some(gap);
        self
    }

    /// Distance below `anchor.bottom()` when placed on a `Bottom*` side.
    pub fn bottom_gap(mut self, gap: Pixels) -> Self {
        self.bottom_gap = Some(gap);
        self
    }

    /// Distance above `anchor.top()` when placed on a `Top*` side.
    pub fn top_gap(mut self, gap: Pixels) -> Self {
        self.top_gap = Some(gap);
        self
    }

    pub fn offset(mut self, offset: Point<Pixels>) -> Self {
        self.offset = offset;
        self
    }

    /// Explicit safe area in parent/stage-local coordinates. Takes precedence over `safe_insets`.
    pub fn safe_bounds(mut self, bounds: Bounds<Pixels>) -> Self {
        self.safe_bounds = Some(bounds);
        self
    }

    /// Insets from the parent container edges defining the safe area when `safe_bounds` is unset.
    pub fn safe_insets(mut self, insets: Edges<Pixels>) -> Self {
        self.safe_insets = Some(insets);
        self
    }

    pub fn auto_flip(mut self, flip: bool) -> Self {
        self.auto_flip = flip;
        self
    }

    pub fn clamp_to_bounds(mut self, clamp: bool) -> Self {
        self.clamp_to_bounds = clamp;
        self
    }
}

/// Resolved window-space origin and final placement produced by [`compute_object_bar_follow_layout`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectBarFollowLayout {
    pub origin: Point<Pixels>,
    pub placement: ObjectBarPlacement,
}

fn raw_follow_origin(
    anchor_bounds: Bounds<Pixels>,
    bar_size: Size<Pixels>,
    placement: ObjectBarPlacement,
    bottom_gap: Pixels,
    top_gap: Pixels,
    offset: Point<Pixels>,
) -> Point<Pixels> {
    let x = match placement {
        ObjectBarPlacement::BottomLeft | ObjectBarPlacement::TopLeft => anchor_bounds.left(),
        ObjectBarPlacement::BottomCenter | ObjectBarPlacement::TopCenter => {
            anchor_bounds.left() + (anchor_bounds.size.width - bar_size.width) * 0.5
        }
        ObjectBarPlacement::BottomRight | ObjectBarPlacement::TopRight => {
            anchor_bounds.right() - bar_size.width
        }
    };
    let y = if placement.is_bottom() {
        anchor_bounds.bottom() + bottom_gap
    } else {
        anchor_bounds.top() - top_gap - bar_size.height
    };
    point(x, y) + offset
}

fn vertical_overflow(
    origin: Point<Pixels>,
    bar_size: Size<Pixels>,
    placement: ObjectBarPlacement,
    safe_bounds: Bounds<Pixels>,
) -> (Pixels, Pixels) {
    let top_over = (safe_bounds.top() - origin.y).max(px(0.0));
    let bot_over = (origin.y + bar_size.height - safe_bounds.bottom()).max(px(0.0));
    let side_over = if placement.is_top() {
        top_over
    } else {
        bot_over
    };
    (side_over, top_over + bot_over)
}

/// Computes the pixel-rounded origin and resolved placement for a follow-object [`ObjectBar`],
/// flipping vertically (`Bottom* <-> Top*`) when the preferred edge overflows `safe_bounds` and
/// clamping inside `safe_bounds`.
#[allow(clippy::too_many_arguments)]
pub fn compute_object_bar_follow_layout(
    anchor_bounds: Bounds<Pixels>,
    bar_size: Size<Pixels>,
    safe_bounds: Bounds<Pixels>,
    placement: ObjectBarPlacement,
    bottom_gap: Pixels,
    top_gap: Pixels,
    offset: Point<Pixels>,
    auto_flip: bool,
    clamp_to_bounds: bool,
) -> ObjectBarFollowLayout {
    let mut resolved = placement;
    let mut origin = raw_follow_origin(
        anchor_bounds,
        bar_size,
        placement,
        bottom_gap,
        top_gap,
        offset,
    );

    if auto_flip {
        let (side_over, total_over) = vertical_overflow(origin, bar_size, placement, safe_bounds);
        if side_over > px(0.0) {
            let opposite = placement.opposite();
            let opp_origin = raw_follow_origin(
                anchor_bounds,
                bar_size,
                opposite,
                bottom_gap,
                top_gap,
                offset,
            );
            let (opp_side_over, opp_total_over) =
                vertical_overflow(opp_origin, bar_size, opposite, safe_bounds);
            if opp_side_over == px(0.0) && opp_total_over < total_over {
                resolved = opposite;
                origin = opp_origin;
            }
        }
    }

    if clamp_to_bounds {
        let min_x = safe_bounds.left();
        let max_x = (safe_bounds.right() - bar_size.width).max(min_x);
        let min_y = safe_bounds.top();
        let max_y = (safe_bounds.bottom() - bar_size.height).max(min_y);
        origin.x = origin.x.clamp(min_x, max_x);
        origin.y = origin.y.clamp(min_y, max_y);
    }

    ObjectBarFollowLayout {
        origin: point(origin.x.round(), origin.y.round()),
        placement: resolved,
    }
}

enum BarSection {
    Group(AnyElement),
    Items(Vec<AnyElement>),
    Typed(ObjectBarGroup),
}

/// Floating contextual property bar for the active canvas object (`DESIGN.md` §2, §9.2).
///
/// Supports:
/// - [`ObjectBar::new(ObjectBarProps)`] for the shape/object preset controls (Kind, Fill, Stroke,
///   Width, Radius, Dimensions, Opacity, Connect/Duplicate/Delete, and pinned Zoom reset).
/// - [`ObjectBar::empty()`] with typed [`ObjectBarItem`] / [`ObjectBarGroup`] builders (`.section()`,
///   `.section_with()`, `.section_group()`, `.item()`, `.trailing_item()`) that automatically
///   inherit `theme`, `density`, compact toolbar sizing, and popup clearance.
/// - Raw element builders (`.group(...)`, `.group_items(...)`, `.child(...)`, `.trailing(...)`).
/// - Follow-object positioning via `.follow(bounds)` or `.follow_with(ObjectBarFollow)` with
///   default `BottomLeft` placement, `Bottom*` → `Top*` auto-flip, and safe-area clamping.
#[derive(IntoElement)]
pub struct ObjectBar {
    id: ElementId,
    props: Option<ObjectBarProps>,
    sections: Vec<BarSection>,
    trailing: Option<AnyElement>,
    trailing_item: Option<ObjectBarItem>,
    max_width: Option<Pixels>,
    follow: Option<ObjectBarFollow>,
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
            trailing_item: None,
            max_width: None,
            follow: None,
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

    /// Appends a section of typed [`ObjectBarItem`] controls wrapped in a transparent
    /// `Frame::small()` row and separated from neighboring sections by a vertical divider.
    ///
    /// Empty or all-hidden sections are omitted automatically.
    pub fn section<I>(self, items: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<ObjectBarItem>,
    {
        self.section_group(ObjectBarGroup::new().items(items))
    }

    /// Appends a section configured via an [`ObjectBarGroup`] builder closure.
    pub fn section_with(self, build: impl FnOnce(ObjectBarGroup) -> ObjectBarGroup) -> Self {
        self.section_group(build(ObjectBarGroup::new()))
    }

    /// Appends a pre-built [`ObjectBarGroup`] section if it has at least one visible item.
    pub fn section_group(mut self, group: ObjectBarGroup) -> Self {
        if !group.is_empty() {
            self.sections.push(BarSection::Typed(group));
        }
        self
    }

    /// Appends a single [`ObjectBarItem`] into the trailing typed section (or starts a new one).
    pub fn item(mut self, item: impl Into<ObjectBarItem>) -> Self {
        let item = item.into();
        if let Some(BarSection::Typed(group)) = self.sections.last_mut() {
            group.items.push(item);
        } else {
            self.sections
                .push(BarSection::Typed(ObjectBarGroup::new().item(item)));
        }
        self
    }

    /// Conditionally appends a single [`ObjectBarItem`] via [`ObjectBar::item`].
    pub fn optional_item(self, item: Option<impl Into<ObjectBarItem>>) -> Self {
        match item {
            Some(item) => self.item(item),
            None => self,
        }
    }

    /// Sets a pinned right-hand trailing [`ObjectBarItem`] that stays visible when scrolling.
    pub fn trailing_item(mut self, item: impl Into<ObjectBarItem>) -> Self {
        self.trailing_item = Some(item.into());
        self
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

    /// Anchors this `ObjectBar` near `anchor` (in parent/stage-local coordinates) using default
    /// [`ObjectBarPlacement::BottomLeft`], `Bottom*` → `Top*` auto-flip, and safe-area clamping.
    pub fn follow(mut self, anchor: Bounds<Pixels>) -> Self {
        self.follow = Some(ObjectBarFollow::new(anchor));
        self
    }

    /// Anchors this `ObjectBar` using a customized [`ObjectBarFollow`] configuration.
    pub fn follow_with(mut self, follow: ObjectBarFollow) -> Self {
        self.follow = Some(follow);
        self
    }

    /// Returns `true` when follow-object positioning is configured on this bar.
    pub fn is_following(&self) -> bool {
        self.follow.is_some()
    }

    /// Applies `insets` as the follow safe area only when following and neither explicit
    /// `safe_bounds` nor `safe_insets` was set by the caller.
    pub fn with_default_safe_insets(mut self, insets: Edges<Pixels>) -> Self {
        if let Some(follow) = &mut self.follow
            && follow.safe_bounds.is_none()
            && follow.safe_insets.is_none()
        {
            follow.safe_insets = Some(insets);
        }
        self
    }

    pub(crate) fn with_default_theme_density(mut self, theme: Theme, density: Density) -> Self {
        if self.theme.is_none() {
            self.theme = Some(theme);
        }
        if self.density.is_none() {
            self.density = Some(density);
        }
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (theme, density) = resolve_theme(cx, self.theme, self.density);
        let sizes = density.sizes();
        let medium_gap = theme.frame.gap(FrameTier::Medium);
        let follow = self.follow;
        let max_width = self.max_width;
        let mut main_groups: Vec<AnyElement> = Vec::new();
        let mut preset_zoom: Option<f32> = None;

        if let Some(props) = self.props {
            preset_zoom = props.zoom;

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
                    .tooltip("Fill")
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
                    .outline(true)
                    .tooltip("Stroke")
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
                ObjectBarItem::number("objbar-stroke-w", props.stroke_width, 0.0..=32.0)
                    .icon("square-dashed")
                    .integer()
                    .step(1.0)
                    .tooltip("Stroke width");
            if let Some(cb) = self.on_stroke_width {
                stroke_num = stroke_num.on_change(move |v, w, cx| cb(v, w, cx));
            }

            let mut radius_num =
                ObjectBarItem::number("objbar-radius", props.corner_radius, 0.0..=120.0)
                    .icon("border-radius")
                    .integer()
                    .step(1.0)
                    .tooltip("Corner radius")
                    .driven(props.radius_driven_by.is_some());
            if let Some(cb) = self.on_corner_radius {
                radius_num = radius_num.on_change(move |v, w, cx| cb(v, w, cx));
            }

            let mut geom_group = Frame::small()
                .transparent()
                .row()
                .align_center()
                .theme(theme.clone())
                .density(density);
            if let Some(el) = ObjectBarItem::from(stroke_num).render_into(&theme, density) {
                geom_group = geom_group.child(el);
            }
            if let Some(el) = ObjectBarItem::from(radius_num).render_into(&theme, density) {
                geom_group = geom_group.child(el);
            }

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
                BarSection::Typed(group) => {
                    if group.visible {
                        let rendered: Vec<AnyElement> = group
                            .items
                            .into_iter()
                            .filter_map(|item| item.render_into(&theme, density))
                            .collect();
                        if !rendered.is_empty() {
                            main_groups.push(
                                Frame::small()
                                    .transparent()
                                    .row()
                                    .align_center()
                                    .theme(theme.clone())
                                    .density(density)
                                    .children(rendered)
                                    .into_any_element(),
                            );
                        }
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
        } else if let Some(item) = self.trailing_item {
            item.render_into(&theme, density).map(|el| {
                Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(el)
                    .into_any_element()
            })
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
            .min_w_0()
            .theme(theme.clone())
            .density(density);
        bar = if let Some(mw) = self.max_width {
            bar.max_width(mw)
        } else {
            bar.max_w_full()
        };

        let enter_id: SharedString = format!("{}-enter", self.id).into();
        let enter_theme = theme.clone();
        let enter_slide = match follow.as_ref().map(|f| f.placement) {
            Some(
                ObjectBarPlacement::TopLeft
                | ObjectBarPlacement::TopCenter
                | ObjectBarPlacement::TopRight,
            ) => SlideDirection::Up,
            _ => SlideDirection::Down,
        };
        if has_main {
            let scroll_handle = window
                .use_keyed_state(
                    SharedString::from(format!("{}-scroll-handle", self.id)),
                    cx,
                    |_, _| gpui::ScrollHandle::new(),
                )
                .read(cx)
                .clone();
            let mut scroll_strip = div()
                .id(self.id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(theme.frame.gap(FrameTier::Medium)))
                .flex_shrink_1()
                .min_w_0()
                .overflow_x_scroll()
                .track_scroll(&scroll_handle)
                .on_scroll(|_, window, cx| {
                    cx.stop_propagation();
                    window.refresh();
                });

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
            let scroll_wrap = div()
                .relative()
                .flex()
                .flex_row()
                .flex_shrink_1()
                .min_w_0()
                .overflow_hidden()
                .child(scroll_strip)
                .child(
                    gpui_duckx_primitives::ScrollEdgeFade::horizontal(&scroll_handle)
                        .surface(SurfaceKind::Floating)
                        .theme(theme.clone())
                        .density(density),
                );
            bar = bar.child(scroll_wrap);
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

        let root = div()
            .relative()
            .flex()
            .flex_row()
            .flex_shrink_1()
            .max_w_full()
            .min_w_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(bar)
            .with_animation(
                enter_id,
                enter_animation(&enter_theme, MotionDuration::Fast),
                move |el, t| {
                    let (_, dy) = enter_slide_offset(enter_slide, DEFAULT_SLIDE_DISTANCE_PX, t);
                    let mut el = el.opacity(t.clamp(0.0, 1.0));
                    if dy != 0.0 {
                        el = el.top(px(dy));
                    }
                    el
                },
            );

        if let Some(follow) = follow {
            let bottom_gap = follow
                .bottom_gap
                .unwrap_or_else(|| px(layout::SELECTION_HANDLE + medium_gap));
            let top_gap = follow
                .top_gap
                .unwrap_or_else(|| px(layout::ROTATION_HANDLE_OFFSET + layout::SELECTION_HANDLE));
            FollowObjectBarElement {
                bar: Some(root.into_any_element()),
                laid_out: None,
                follow,
                bottom_gap,
                top_gap,
                max_width,
            }
            .into_any_element()
        } else {
            root.into_any_element()
        }
    }
}

struct FollowObjectBarElement {
    bar: Option<AnyElement>,
    laid_out: Option<AnyElement>,
    follow: ObjectBarFollow,
    bottom_gap: Pixels,
    top_gap: Pixels,
    max_width: Option<Pixels>,
}

impl Element for FollowObjectBarElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let layout_id = window.request_layout(
            Style {
                position: Position::Absolute,
                inset: Edges::all(Length::Definite(px(0.0).into())),
                ..Style::default()
            },
            [],
            cx,
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(bar) = self.bar.take() else {
            return;
        };
        let anchor_win = Bounds::new(
            bounds.origin + self.follow.anchor.origin,
            self.follow.anchor.size,
        );
        let safe_win = if let Some(local) = self.follow.safe_bounds {
            Bounds::new(bounds.origin + local.origin, local.size)
        } else {
            let insets = self
                .follow
                .safe_insets
                .unwrap_or_else(|| Edges::all(px(layout::CHROME_GAP)));
            Bounds::new(
                point(bounds.origin.x + insets.left, bounds.origin.y + insets.top),
                size(
                    (bounds.size.width - insets.left - insets.right).max(px(1.0)),
                    (bounds.size.height - insets.top - insets.bottom).max(px(1.0)),
                ),
            )
        };
        let effective_max_w = match self.max_width {
            Some(mw) => mw.min(safe_win.size.width),
            None => safe_win.size.width,
        }
        .max(px(1.0));
        let mut wrapper = div()
            .flex()
            .flex_row()
            .max_w(effective_max_w)
            .min_w_0()
            .child(bar)
            .into_any_element();
        let bar_size = wrapper.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        let follow_layout = compute_object_bar_follow_layout(
            anchor_win,
            bar_size,
            safe_win,
            self.follow.placement,
            self.bottom_gap,
            self.top_gap,
            self.follow.offset,
            self.follow.auto_flip,
            self.follow.clamp_to_bounds,
        );
        wrapper.prepaint_at(follow_layout.origin, window, cx);
        self.laid_out = Some(wrapper);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(mut wrapper) = self.laid_out.take() {
            wrapper.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, Edges, point, px, size};
    use gpui_duckx_theme::Color;

    use super::{
        BarSection, ObjectBar, ObjectBarFollow, ObjectBarPlacement,
        compute_object_bar_follow_layout,
    };
    use crate::object_bar_items::{ObjectBarBadge, ObjectBarButton, ObjectBarGroup, ObjectBarItem};

    fn safe_rect() -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(62.0), px(38.0)), size(px(900.0), px(650.0)))
    }

    #[test]
    fn follow_layout_defaults_to_bottom_left_when_room_available() {
        let anchor = Bounds::new(point(px(200.0), px(200.0)), size(px(160.0), px(100.0)));
        let bar = size(px(300.0), px(32.0));
        let layout = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe_rect(),
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(layout.placement, ObjectBarPlacement::BottomLeft);
        assert_eq!(layout.origin, point(px(200.0), px(314.0)));
    }

    #[test]
    fn follow_layout_flips_from_bottom_left_to_top_left_on_bottom_overflow() {
        let safe = safe_rect(); // bottom = 688
        let anchor = Bounds::new(point(px(200.0), px(570.0)), size(px(160.0), px(100.0)));
        let bar = size(px(300.0), px(32.0));
        // BottomLeft would put y = 670 + 14 = 684 -> bottom = 716 > 688
        let layout = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(layout.placement, ObjectBarPlacement::TopLeft);
        // TopLeft puts y = 570 - 32 - 32 = 506
        assert_eq!(layout.origin, point(px(200.0), px(506.0)));
    }

    #[test]
    fn follow_layout_flips_from_top_left_to_bottom_left_on_top_overflow() {
        let safe = safe_rect(); // top = 38
        let anchor = Bounds::new(point(px(200.0), px(50.0)), size(px(160.0), px(100.0)));
        let bar = size(px(300.0), px(32.0));
        let layout = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::TopLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(layout.placement, ObjectBarPlacement::BottomLeft);
        assert_eq!(layout.origin, point(px(200.0), px(164.0)));
    }

    #[test]
    fn follow_layout_clamps_all_four_edges_to_safe_bounds() {
        let safe = safe_rect(); // x: 62..962, y: 38..688
        let bar = size(px(300.0), px(32.0));

        // Object way off top-left
        let top_left = compute_object_bar_follow_layout(
            Bounds::new(point(px(-200.0), px(-150.0)), size(px(80.0), px(60.0))),
            bar,
            safe,
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(top_left.origin, point(px(62.0), px(38.0)));

        // Object way off bottom-right
        let bot_right = compute_object_bar_follow_layout(
            Bounds::new(point(px(1200.0), px(900.0)), size(px(80.0), px(60.0))),
            bar,
            safe,
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        // right limit = 962 - 300 = 662; bottom limit = 688 - 32 = 656
        assert_eq!(bot_right.origin, point(px(662.0), px(656.0)));
    }

    #[test]
    fn follow_layout_does_not_jump_for_oversized_object_spanning_both_edges() {
        let safe = safe_rect(); // top = 38, bottom = 688
        let anchor = Bounds::new(point(px(150.0), px(-100.0)), size(px(400.0), px(900.0)));
        let bar = size(px(260.0), px(32.0));
        let layout = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(layout.placement, ObjectBarPlacement::BottomLeft);
        assert_eq!(layout.origin, point(px(150.0), px(656.0)));
    }

    #[test]
    fn follow_layout_supports_alignments_and_auto_flip_clamp_toggles() {
        let safe = safe_rect();
        let anchor = Bounds::new(point(px(300.0), px(200.0)), size(px(100.0), px(80.0)));
        let bar = size(px(200.0), px(32.0));

        let bc = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::BottomCenter,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(bc.origin, point(px(250.0), px(294.0)));

        let br = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::BottomRight,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(br.origin, point(px(200.0), px(294.0)));

        let tc = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::TopCenter,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(tc.origin, point(px(250.0), px(136.0)));

        let tr = compute_object_bar_follow_layout(
            anchor,
            bar,
            safe,
            ObjectBarPlacement::TopRight,
            px(14.0),
            px(32.0),
            point(px(0.0), px(0.0)),
            true,
            true,
        );
        assert_eq!(tr.origin, point(px(200.0), px(136.0)));

        // Disabling auto_flip + clamp_to_bounds preserves raw out-of-bounds origin
        let raw_anchor = Bounds::new(point(px(10.0), px(670.0)), size(px(80.0), px(40.0)));
        let raw = compute_object_bar_follow_layout(
            raw_anchor,
            bar,
            safe,
            ObjectBarPlacement::BottomLeft,
            px(14.0),
            px(32.0),
            point(px(2.0), px(3.0)),
            false,
            false,
        );
        assert_eq!(raw.placement, ObjectBarPlacement::BottomLeft);
        assert_eq!(raw.origin, point(px(12.0), px(727.0)));
    }

    #[test]
    fn object_bar_follow_builders_preserve_explicit_safe_area() {
        let anchor = Bounds::new(point(px(100.0), px(100.0)), size(px(120.0), px(80.0)));
        let default_insets = Edges::all(px(16.0));
        let explicit_insets = Edges::all(px(24.0));
        let explicit_bounds = safe_rect();

        let auto_bar = ObjectBar::empty()
            .follow(anchor)
            .with_default_safe_insets(default_insets);
        assert!(auto_bar.is_following());
        assert_eq!(
            auto_bar.follow.as_ref().and_then(|f| f.safe_insets),
            Some(default_insets)
        );

        let keep_insets = ObjectBar::empty()
            .follow_with(ObjectBarFollow::new(anchor).safe_insets(explicit_insets))
            .with_default_safe_insets(default_insets);
        assert_eq!(
            keep_insets.follow.as_ref().and_then(|f| f.safe_insets),
            Some(explicit_insets)
        );

        let keep_bounds = ObjectBar::empty()
            .follow_with(ObjectBarFollow::new(anchor).safe_bounds(explicit_bounds))
            .with_default_safe_insets(default_insets);
        assert_eq!(
            keep_bounds.follow.as_ref().and_then(|f| f.safe_bounds),
            Some(explicit_bounds)
        );
        assert_eq!(
            keep_bounds.follow.as_ref().and_then(|f| f.safe_insets),
            None
        );
    }

    #[test]
    fn typed_sections_and_trailing_item_skip_empty_or_hidden_groups() {
        let bar = ObjectBar::empty()
            .id("test-bar")
            .section([ObjectBarItem::badge("Hidden").visible(false)])
            .section_group(
                ObjectBarGroup::new()
                    .item(ObjectBarItem::text("Skipped"))
                    .visible(false),
            )
            .section([ObjectBarItem::badge("Text").icon("typography").filled(true)])
            .section_with(|g| {
                g.item(ObjectBarItem::icon_button("bold", "bold"))
                    .item(ObjectBarItem::popover("round", "border-corner-rounded"))
                    .when(false, |g| g.item(ObjectBarItem::icon_button("nope", "x")))
            })
            .section([ObjectBarItem::color("fill", Color::hex(0xf7995e)).label("Fill")])
            .optional_item(None::<ObjectBarBadge>)
            .trailing_item(ObjectBarItem::button("zoom", "100%").icon("zoom-reset"));

        assert_eq!(bar.sections.len(), 3);
        assert!(matches!(bar.sections[0], BarSection::Typed(ref g) if g.items.len() == 1));
        assert!(matches!(bar.sections[1], BarSection::Typed(ref g) if g.items.len() == 2));
        assert!(matches!(bar.sections[2], BarSection::Typed(ref g) if g.items.len() == 1));
        assert!(bar.trailing_item.is_some());

        // Appending `.item(...)` merges into the trailing typed section.
        let bar = bar.item(ObjectBarButton::icon_square("del", "trash").danger(true));
        assert_eq!(bar.sections.len(), 3);
        assert!(matches!(bar.sections[2], BarSection::Typed(ref g) if g.items.len() == 2));
    }
}
