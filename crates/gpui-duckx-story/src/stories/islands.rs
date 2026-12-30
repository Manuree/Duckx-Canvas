//! Dedicated stories for `gpui-duckx-desktop` floating islands & node UI:
//! `WindowTitleBar`, `ToolDock`, `ObjectBar`, `ContextMenu`, `SelectionOverlay` / `SelectionMarquee`,
//! `SocketPicker` / `WirePreview` / `DrivenBadge`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, DispatchPhase, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point, SharedString, Styled,
    canvas, div, point, px, size,
};
use gpui_duckx::{
    Badge, Button, CanvasGrid, CanvasHandle, CanvasPointer, CanvasSelection, CanvasShape,
    CanvasWorkspace, Color, Column, ContextMenu, Divider, DrivenBadge, DropdownOption, FillPreview,
    Frame, FrameTier, NewDocumentModal, NodeCard, NodeConnectFlow, NodeField, NodeFileFilter,
    NodeFlowTargetAction, NodeSocketOverlay, NodeStatusKind, NodeWireCut, NumberInput, ObjectBar,
    ObjectBarFollow, ObjectBarItem, ObjectBarPlacement, OpenDocumentModal, PopoverPlacement,
    RecentDocumentEntry, Row, ScaleHandle, SegmentedControl, SegmentedOption, SelectionHandle,
    SelectionMarquee, SelectionOverlay, Slider, SocketDefUi, SocketDirectionUi, SocketPicker,
    SocketTypeUi, SurfaceKind, Switch, Text, ToggleButton, ToolDock, WIRE_HIT_TOLERANCE_PX,
    WindowTitleBar, WireCutOverlay, WirePreview, WireTooltip, WireTooltipHorizontal,
    chrome_layout as layout, desktop::selection::box_corners, hit_test_shapes,
    socket_picker_position, socket_wire_anchor_by_key_with_width, to_hsla, wire_bezier_point,
    wire_hit_test, wire_tooltip_height, wire_tooltip_placement,
};

use crate::state::{NodeDemoWire, NodeObjDrag, StoryId};
use crate::stories::{bind, bind0, component_header_card, section_card, section_card_controls};
use crate::story_shell::StoryApp;

pub fn render_title_bar(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Switch::new("tb-story-dirty", app.state.titlebar_dirty)
                .label("Dirty indicator dot (.dirty(true))")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.titlebar_dirty = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    let basic_bar = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::small()
                .overflow_hidden()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    WindowTitleBar::new("Untitled Board.duckx")
                        .subtitle("Saved locally")
                        .dirty(app.state.titlebar_dirty)
                        .interactive_window_controls(false)
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    let slotted_bar = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Frame::small()
                .overflow_hidden()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    WindowTitleBar::new("Duckx Canvas")
                        .subtitle("Design System.duckx")
                        .dirty(app.state.titlebar_dirty)
                        .interactive_window_controls(false)
                        .left_slot(
                            Badge::new("100%")
                                .icon("search")
                                .theme(theme.clone())
                                .density(density),
                        )
                        .center_slot(
                            Row::new()
                                .gap_medium()
                                .theme(theme.clone())
                                .child(
                                    Button::new("Canvas")
                                        .id("tb-slot-canvas")
                                        .compact()
                                        .selected(true)
                                        .theme(theme.clone())
                                        .density(density),
                                )
                                .child(
                                    Button::new("Export")
                                        .id("tb-slot-export")
                                        .compact()
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        )
                        .right_slot(
                            Button::new("Share")
                                .id("tb-slot-share")
                                .compact()
                                .primary()
                                .icon("sparkles")
                                .theme(theme.clone())
                                .density(density),
                        )
                        .theme(theme.clone())
                        .density(density),
                ),
        );

    vec![
        component_header_card(StoryId::WindowTitleBar, app, cx),
        section_card(
            "TitleBar States & Slots",
            "Window controls are non-destructive inside the preview",
            theme,
            density,
            Column::new()
                .fill()
                .gap_large()
                .theme(theme.clone())
                .child(controls)
                .child(
                    Text::new("Standard + Dirty Dot")
                        .sm()
                        .semibold()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(basic_bar)
                .child(
                    Text::new("With Left, Center & Right Slots")
                        .sm()
                        .semibold()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(slotted_bar),
        ),
    ]
}

pub fn render_tool_dock(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let tool_info = match app.state.island_dock_tool.as_ref() {
        "select" => ("Select", "V", "Select, move, resize, and rotate objects"),
        "image" => ("Image", "I", "Place PNG/WebP/JPEG image asset onto canvas"),
        "text" => ("Text", "T", "Create editable rich text node"),
        "code" => ("Code Block", "C", "Insert syntax-highlighted code block"),
        "markdown" => ("Markdown", "M", "Insert formatted Markdown card"),
        "bookmark" => ("Bookmark", "B", "Insert web bookmark card"),
        "rect" => ("Rectangle", "R", "Draw vector rectangle with corner radius"),
        "ellipse" => ("Ellipse", "E", "Draw vector ellipse or circle"),
        "polygon" => ("Polygon", "H", "Draw multi-sided polygon shape"),
        "line" => ("Line / Arrow", "L", "Draw straight or arrow connector line"),
        "path" => ("Bezier Path", "P", "Plot vector Bezier path points"),
        "draw" => ("Draw / Ink", "N", "Freehand vector ink stroke"),
        "frame" => ("Frame", "—", "Create Bento / container frame"),
        "todo" => ("Todo List", "—", "Interactive checklist card"),
        "ascii" => ("ASCII Artboard", "—", "Monospace ASCII diagram board"),
        "assets" => (
            "Assets Panel",
            "—",
            "Open Tabler SVG / Emoji / Asset browser",
        ),
        "settings" => ("Settings", "—", "Open workspace & theme preferences"),
        other => (other, "—", "Selected dock tool"),
    };

    let dock = ToolDock::standard(app.state.island_dock_tool.clone())
        .max_height(px(460.0))
        .on_select(bind(cx, |this, tool, _, cx| {
            this.state.island_last_action = SharedString::from(format!("Tool: {tool}"));
            this.state.island_dock_tool = tool;
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let info_panel = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .width(px(340.0))
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .justify_between()
                .child(
                    Text::new("Selected Tool")
                        .sm()
                        .semibold()
                        .secondary()
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!("Shortcut: {}", tool_info.1))
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Text::new(tool_info.0)
                .xl()
                .semibold()
                .primary()
                .theme(theme.clone()),
        )
        .child(
            Text::new(format!("id: \"{}\"", app.state.island_dock_tool))
                .sm()
                .mono()
                .active()
                .theme(theme.clone()),
        )
        .child(Text::new(tool_info.2).sm().muted().theme(theme.clone()));

    vec![
        component_header_card(StoryId::ToolDock, app, cx),
        section_card(
            "ToolDock::standard",
            "Hover icons for Tooltip + shortcut; click any tool to switch active state",
            theme,
            density,
            Row::new()
                .align_center(false)
                .wrap()
                .gap_large()
                .theme(theme.clone())
                .child(dock)
                .child(info_panel),
        ),
    ]
}

fn format_selection_handle(handle: Option<SelectionHandle>) -> SharedString {
    match handle {
        None => "Active handle: none (click any handle)".into(),
        Some(SelectionHandle::Scale(s)) => SharedString::from(format!("Active: Scale::{s:?}")),
        Some(SelectionHandle::Rotate) => "Active: Rotate".into(),
        Some(SelectionHandle::CornerRadius(i)) => {
            SharedString::from(format!("Active: CornerRadius({i})"))
        }
    }
}

fn attach_selection_callbacks(
    overlay: SelectionOverlay,
    cx: &Context<StoryApp>,
) -> SelectionOverlay {
    let v_scale = cx.entity();
    let v_rot = cx.entity();
    let v_rad = cx.entity();
    overlay
        .on_scale_handle_down(move |handle: ScaleHandle, _pos, _, cx| {
            v_scale.update(cx, |this, cx| {
                this.state.selection_active_handle = Some(SelectionHandle::Scale(handle));
                this.state.island_last_action =
                    SharedString::from(format!("Handle: Scale::{handle:?}"));
                cx.notify();
            });
        })
        .on_rotate_handle_down(move |_pos, _, cx| {
            v_rot.update(cx, |this, cx| {
                this.state.selection_active_handle = Some(SelectionHandle::Rotate);
                this.state.island_last_action = "Handle: Rotate".into();
                cx.notify();
            });
        })
        .on_radius_handle_down(move |corner, _pos, _, cx| {
            v_rad.update(cx, |this, cx| {
                this.state.selection_active_handle = Some(SelectionHandle::CornerRadius(corner));
                this.state.island_last_action =
                    SharedString::from(format!("Handle: CornerRadius({corner})"));
                cx.notify();
            });
        })
}

pub fn render_object_bar(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let obj = &app.state.island_object_bar;
    let is_driven = app.state.island_fill_driven || app.state.story_driven;

    let mut bar_props = obj.clone();
    if is_driven {
        bar_props.fill_driven_by = Some("Source.color".into());
    }

    let object_bar = ObjectBar::new(bar_props)
        .id("story-objbar-scroll")
        .on_toggle_fill_picker(bind0(cx, |this, _, cx| {
            let next = !this.state.island_object_bar.fill_picker_open;
            this.state.island_object_bar.fill_picker_open = next;
            if next {
                this.state.island_object_bar.stroke_picker_open = false;
            }
            cx.notify();
        }))
        .on_close_fill_picker(bind0(cx, |this, _, cx| {
            if this.state.island_object_bar.fill_picker_open {
                this.state.island_object_bar.fill_picker_open = false;
                cx.notify();
            }
        }))
        .on_fill_change(bind(cx, |this, c, _, cx| {
            this.state.island_object_bar.fill = c;
            cx.notify();
        }))
        .on_toggle_stroke_picker(bind0(cx, |this, _, cx| {
            let next = !this.state.island_object_bar.stroke_picker_open;
            this.state.island_object_bar.stroke_picker_open = next;
            if next {
                this.state.island_object_bar.fill_picker_open = false;
            }
            cx.notify();
        }))
        .on_close_stroke_picker(bind0(cx, |this, _, cx| {
            if this.state.island_object_bar.stroke_picker_open {
                this.state.island_object_bar.stroke_picker_open = false;
                cx.notify();
            }
        }))
        .on_stroke_change(bind(cx, |this, c, _, cx| {
            this.state.island_object_bar.stroke = c;
            cx.notify();
        }))
        .on_stroke_width(bind(cx, |this, w, _, cx| {
            this.state.island_object_bar.stroke_width = w;
            cx.notify();
        }))
        .on_corner_radius(bind(cx, |this, r: f32, _, cx| {
            this.state.island_object_bar.corner_radius = r.round();
            cx.notify();
        }))
        .on_opacity(bind(cx, |this, o, _, cx| {
            this.state.island_object_bar.opacity = o;
            cx.notify();
        }))
        .on_connect_output(bind0(cx, |this, _, cx| {
            this.state.island_last_action = "Connect Output clicked".into();
            cx.notify();
        }))
        .on_duplicate(bind0(cx, |this, _, cx| {
            this.state.island_last_action = "Duplicated object".into();
            cx.notify();
        }))
        .on_delete(bind0(cx, |this, _, cx| {
            this.state.island_last_action = "Deleted object".into();
            cx.notify();
        }))
        .on_zoom_reset(bind0(cx, |this, _, cx| {
            this.state.island_object_bar.zoom = Some(1.0);
            this.state.island_last_action = "Zoom reset to 100%".into();
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let rect_fill = if is_driven { theme.accent } else { obj.fill };
    let effective_bg = rect_fill.opacity(obj.opacity).over(theme.canvas.bg);
    let rect_fg = if Color::contrast_ratio(Color::WHITE, effective_bg)
        >= Color::contrast_ratio(Color::BLACK, effective_bg)
    {
        Color::WHITE
    } else {
        Color::BLACK
    };

    let mock_rect = div()
        .w(px(240.0))
        .h(px(136.0))
        .p(px(theme.frame.large.padding))
        .rounded(px(obj.corner_radius))
        .bg(to_hsla(rect_fill.opacity(obj.opacity)))
        .border(px(obj.stroke_width))
        .border_color(to_hsla(obj.stroke))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            Row::new()
                .fill()
                .justify_between()
                .theme(theme.clone())
                .child(
                    Text::new("Rectangle #2")
                        .md()
                        .semibold()
                        .color(rect_fg)
                        .theme(theme.clone()),
                )
                .child(
                    Badge::new(format!(
                        "R {:.0} · W {:.1}",
                        obj.corner_radius, obj.stroke_width
                    ))
                    .theme(theme.clone())
                    .density(density),
                ),
        )
        .child(if is_driven {
            DrivenBadge::new("fill ← Source.color")
                .theme(theme.clone())
                .density(density)
                .into_any_element()
        } else {
            Text::new(format!(
                "Opacity {:.0}% · {}",
                obj.opacity * 100.0,
                obj.fill.to_hex()
            ))
            .xs()
            .mono()
            .color(rect_fg.opacity(0.9))
            .theme(theme.clone())
            .into_any_element()
        });

    let rect_overlay = attach_selection_callbacks(
        SelectionOverlay::new(px(240.0), px(136.0))
            .corner_radius(obj.corner_radius)
            .active_handle(app.state.selection_active_handle)
            .theme(theme.clone())
            .density(density),
        cx,
    );

    let stage = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Frame::medium()
                .transparent()
                .row()
                .wrap()
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Switch::new("objbar-drv-sw", app.state.island_fill_driven)
                        .label("Driven Fill (Node link)")
                        .on_toggle(bind(cx, |this, v, _, cx| {
                            this.state.island_fill_driven = v;
                            cx.notify();
                        }))
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new(app.state.island_last_action.clone())
                        .icon("info-circle")
                        .filled(true)
                        .theme(theme.clone())
                        .density(density),
                )
                .child(
                    Badge::new(format_selection_handle(app.state.selection_active_handle))
                        .theme(theme.clone())
                        .density(density),
                ),
        )
        .child(object_bar)
        .child(
            div()
                .w_full()
                .pt(px(layout::ROTATION_HANDLE_OFFSET + layout::SELECTION_HANDLE))
                .pb(px(layout::SELECTION_HANDLE))
                .flex()
                .justify_center()
                .items_center()
                .child(
                    div()
                        .relative()
                        .w(px(240.0))
                        .h(px(136.0))
                        .child(mock_rect)
                        .child(div().absolute().inset_0().child(rect_overlay)),
                ),
        );

    let text_bar = ObjectBar::empty()
        .id("story-objbar-text")
        .group_items([Badge::new("Text")
            .icon("typography")
            .filled(true)
            .theme(theme.clone())
            .density(density)])
        .group_items([
            Button::icon_square("bold")
                .id("story-tb-bold")
                .small()
                .selected(true)
                .tooltip("Bold")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Text: Bold".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
            Button::icon_square("italic")
                .id("story-tb-italic")
                .small()
                .tooltip("Italic")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Text: Italic".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
            Button::icon_square("align-center")
                .id("story-tb-align")
                .small()
                .tooltip("Align Center")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Text: Align Center".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        ])
        .trailing(
            Button::new("100%")
                .id("story-text-zoom")
                .small()
                .icon("zoom-reset")
                .tooltip("Reset Zoom")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Zoom reset (Text bar)".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .theme(theme.clone())
        .density(density);

    let image_bar = ObjectBar::empty()
        .id("story-objbar-image")
        .group_items([Badge::new("Image")
            .icon("photo")
            .filled(true)
            .theme(theme.clone())
            .density(density)])
        .group_items([
            Button::icon_square("flip-horizontal")
                .id("story-img-fliph")
                .small()
                .tooltip("Flip Horizontal")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Image: Flip H".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
            Button::icon_square("flip-vertical")
                .id("story-img-flipv")
                .small()
                .tooltip("Flip Vertical")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Image: Flip V".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
            Button::icon_square("crop")
                .id("story-img-crop")
                .small()
                .tooltip("Crop Image")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Image: Crop".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        ])
        .trailing(
            Button::new("100%")
                .id("story-img-zoom")
                .small()
                .icon("zoom-reset")
                .tooltip("Reset Zoom")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Zoom reset (Image bar)".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .theme(theme.clone())
        .density(density);

    let empty_zoom_bar = ObjectBar::empty()
        .id("story-objbar-zoom-only")
        .trailing(
            Button::new("100%")
                .id("story-empty-zoom")
                .small()
                .icon("zoom-reset")
                .tooltip("Reset Zoom")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.island_last_action = "Zoom reset (Empty selection)".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .theme(theme.clone())
        .density(density);

    let composable_examples = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .child(
            Text::new("Text Mode (ObjectBar::empty())")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(text_bar)
        .child(
            Text::new("Image Mode (ObjectBar::empty())")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(image_bar)
        .child(
            Text::new("Empty Selection — Zoom-Only Trailing Bar")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(empty_zoom_bar);

    let follow_anchor = Bounds::new(
        point(
            px(app.state.objbar_follow_pos[0]),
            px(app.state.objbar_follow_pos[1]),
        ),
        size(px(180.0), px(96.0)),
    );
    let follow_placement = app.state.objbar_follow_placement;
    let stroke_width_item = ObjectBarItem::number(
        "story-follow-stroke-w",
        app.state.island_object_bar.stroke_width,
        0.0..=32.0,
    )
    .icon("line")
    .integer()
    .active(app.state.objbar_dash_open)
    .tooltip("Stroke width")
    .on_change(bind(cx, |this, v, _, cx| {
        this.state.island_object_bar.stroke_width = v;
        cx.notify();
    }))
    .on_icon_click(bind0(cx, |this, _, cx| {
        this.state.objbar_dash_open = !this.state.objbar_dash_open;
        cx.notify();
    }));

    let dash_popover = ObjectBarItem::popover_for("story-follow-dash-pop", stroke_width_item)
        .open(app.state.objbar_dash_open)
        .placement(PopoverPlacement::BottomLeft)
        .frame(Frame::medium().row().align_center())
        .on_close(bind0(cx, |this, _, cx| {
            this.state.objbar_dash_open = false;
            cx.notify();
        }))
        .content({
            let dashed = app.state.objbar_stroke_dashed;
            let dash_len = app.state.objbar_dash_length;
            let dash_gap = app.state.objbar_dash_gap;
            let cx_toggle = cx.entity();
            let cx_len = cx.entity();
            let cx_gap = cx.entity();
            move |theme, density| {
                Row::new()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .child(
                        Button::icon_square("square-dashed")
                            .id("story-dash-toggle")
                            .small()
                            .selected(dashed)
                            .tooltip("Dashed stroke")
                            .on_click(move |_, cx| {
                                cx_toggle.update(cx, |this, cx| {
                                    this.state.objbar_stroke_dashed =
                                        !this.state.objbar_stroke_dashed;
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        NumberInput::new("story-dash-len", dash_len, 1.0..=64.0)
                            .compact()
                            .integer()
                            .show_steppers(false)
                            .width(NumberInput::compact_digits_width(3, theme, density))
                            .tooltip("Dash length")
                            .on_change(move |v, _, cx| {
                                cx_len.update(cx, |this, cx| {
                                    this.state.objbar_dash_length = v;
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .child(
                        NumberInput::new("story-dash-gap", dash_gap, 1.0..=64.0)
                            .compact()
                            .integer()
                            .show_steppers(false)
                            .width(NumberInput::compact_digits_width(3, theme, density))
                            .tooltip("Dash gap")
                            .on_change(move |v, _, cx| {
                                cx_gap.update(cx, |this, cx| {
                                    this.state.objbar_dash_gap = v;
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .into_any_element()
            }
        });

    let follow_bar = ObjectBar::empty()
        .id("story-objbar-follow-demo")
        .follow_with(ObjectBarFollow::new(follow_anchor).placement(follow_placement))
        .section([dash_popover])
        .theme(theme.clone())
        .density(density);

    let follow_preview = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .child(
            Row::new().wrap().gap_small().theme(theme.clone()).children(
                ObjectBarPlacement::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(ix, p)| {
                        Button::new(format!("{p:?}"))
                            .id(SharedString::from(format!("story-follow-plc-{ix}")))
                            .small()
                            .selected(follow_placement == p)
                            .on_click(bind0(cx, move |this, _, cx| {
                                this.state.objbar_follow_placement = p;
                                this.state.objbar_follow_pos = match p {
                                    ObjectBarPlacement::BottomLeft
                                    | ObjectBarPlacement::BottomCenter
                                    | ObjectBarPlacement::BottomRight => [120.0, 72.0],
                                    _ => [120.0, 148.0],
                                };
                                cx.notify();
                            }))
                            .theme(theme.clone())
                            .density(density)
                    }),
            ),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(280.0))
                .rounded(px(theme.frame.radius(FrameTier::Medium)))
                .bg(to_hsla(theme.canvas.bg))
                .border_1()
                .border_color(to_hsla(theme.border))
                .child(
                    div()
                        .absolute()
                        .left(follow_anchor.origin.x)
                        .top(follow_anchor.origin.y)
                        .w(follow_anchor.size.width)
                        .h(follow_anchor.size.height)
                        .rounded(px(theme.frame.radius(FrameTier::Small)))
                        .bg(to_hsla(theme.accent.opacity(0.18)))
                        .border_1()
                        .border_color(to_hsla(theme.accent)),
                )
                .child(follow_bar),
        );

    vec![
        component_header_card(StoryId::ObjectBar, app, cx),
        section_card(
            "ObjectBar + Live Target Preview",
            "Compact Fill & Stroke pickers, W/R inputs, dimensions, opacity, actions & pinned Zoom",
            theme,
            density,
            stage,
        ),
        section_card(
            "Composable ObjectBar::empty() Modes",
            "Per-object tool groups + pinned trailing Zoom pill via .group_items() & .trailing()",
            theme,
            density,
            composable_examples,
        ),
        section_card(
            "Follow ObjectBar & Dash Popover",
            "ObjectBarFollow placement, auto-flip, and ObjectBarItem::popover_for",
            theme,
            density,
            follow_preview,
        ),
    ]
}

pub fn render_context_menu(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();

    let menu = ContextMenu::sample_object_menu()
        .open_submenu(app.state.island_open_submenu.clone())
        .on_submenu_change(bind(cx, |this, sub: Option<SharedString>, _, cx| {
            if this.state.island_open_submenu != sub {
                this.state.island_open_submenu = sub;
                cx.notify();
            }
        }))
        .on_select(bind(cx, |this, action: SharedString, _, cx| {
            this.state.island_open_submenu = None;
            this.state.island_last_action = SharedString::from(format!("Menu: {action}"));
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);

    let status_panel = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .width(px(260.0))
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Event Log")
                .sm()
                .semibold()
                .secondary()
                .theme(theme.clone()),
        )
        .child(Divider::horizontal().theme(theme.clone()))
        .child(
            Badge::new(app.state.island_last_action.clone())
                .icon("info-circle")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Text::new(format!(
                "Open submenu: {}",
                app.state
                    .island_open_submenu
                    .as_deref()
                    .unwrap_or("none (hover Z-Order or AI Translate)")
            ))
            .xs()
            .mono()
            .muted()
            .theme(theme.clone()),
        );

    // Reserve horizontal room between menu and status panel so flyout submenus open cleanly.
    let stage = div().w_full().min_h(px(340.0)).child(
        Row::new()
            .fill()
            .align_center(false)
            .justify_between()
            .wrap()
            .gap_large()
            .theme(theme.clone())
            .child(menu)
            .child(status_panel),
    );

    vec![
        component_header_card(StoryId::ContextMenu, app, cx),
        section_card(
            "ContextMenu with Flyout Submenus",
            "Hover or click 'Z-Order' / 'AI Translate' to open flyout submenus",
            theme,
            density,
            stage,
        ),
    ]
}

pub fn render_selection(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let rot = app.state.selection_rotation_deg;
    let corner_r = app.state.selection_corner_radius;
    let corners = box_corners(px(220.0), px(130.0), rot);
    let obj_fill = to_hsla(theme.accent.opacity(0.22));
    let line_color = to_hsla(theme.text.primary);

    let controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Switch::new("sel-rot-sw", app.state.selection_show_rotate)
                .label("show_rotation_handle()")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.selection_show_rotate = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("sel-rad-sw", app.state.selection_show_radius)
                .label("corner_radius() handles")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.selection_show_radius = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("sel-rot-deg", rot, -180.0..=180.0)
                .label("Rotation")
                .unit("°")
                .precision(0)
                .width(px(190.0))
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.selection_rotation_deg = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Slider::new("sel-rad-px", corner_r, 0.0..=48.0)
                .label("Corner Radius")
                .unit("px")
                .precision(0)
                .width(px(190.0))
                .on_change(bind(cx, |this, v: f32, _, cx| {
                    this.state.selection_corner_radius = v.round();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(format_selection_handle(app.state.selection_active_handle))
                .icon("pointer")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    let stage_pad = px(72.0);
    let box_overlay = attach_selection_callbacks(
        SelectionOverlay::new(px(220.0), px(130.0))
            .rotation_degrees(rot)
            .show_rotation_handle(app.state.selection_show_rotate)
            .corner_radii(app.state.selection_show_radius.then_some([corner_r; 4]))
            .active_handle(app.state.selection_active_handle)
            .theme(theme.clone())
            .density(density),
        cx,
    );

    let rotated_rect_paint = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let o = bounds.origin;
            let mut pb = PathBuilder::fill();
            pb.move_to(point(o.x + corners[0].x, o.y + corners[0].y));
            pb.line_to(point(o.x + corners[1].x, o.y + corners[1].y));
            pb.line_to(point(o.x + corners[2].x, o.y + corners[2].y));
            pb.line_to(point(o.x + corners[3].x, o.y + corners[3].y));
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, obj_fill);
            }
        },
    )
    .absolute()
    .inset_0();

    let selected_box = div().p(stage_pad).child(
        div()
            .relative()
            .w(px(220.0))
            .h(px(130.0))
            .child(rotated_rect_paint)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Text::new(format!("Oriented Box ({rot:.0}°)"))
                            .sm()
                            .medium()
                            .primary()
                            .theme(theme.clone()),
                    ),
            )
            .child(div().absolute().inset_0().child(box_overlay)),
    );

    let line_start = point(px(24.0), px(96.0));
    let line_end = point(px(196.0), px(42.0));
    let line_overlay = attach_selection_callbacks(
        SelectionOverlay::line(line_start, line_end)
            .show_rotation_handle(app.state.selection_show_rotate)
            .active_handle(app.state.selection_active_handle)
            .theme(theme.clone())
            .density(density),
        cx,
    );
    let line_preview = div().p(stage_pad).child(
        div()
            .relative()
            .w(px(220.0))
            .h(px(130.0))
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let o = bounds.origin;
                        let mut pb = PathBuilder::stroke(px(2.5));
                        pb.move_to(point(o.x + line_start.x, o.y + line_start.y));
                        pb.line_to(point(o.x + line_end.x, o.y + line_end.y));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, line_color);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(line_overlay)
            .child(
                div().absolute().bottom_0().left_0().child(
                    Text::new("SelectionOverlay::line()")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
            ),
    );

    let marquee_box = div().p(stage_pad).child(
        div()
            .relative()
            .w(px(180.0))
            .h(px(110.0))
            .child(
                SelectionMarquee::new(px(180.0), px(110.0))
                    .theme(theme.clone())
                    .density(density),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Text::new("SelectionMarquee (1px)")
                            .sm()
                            .medium()
                            .primary()
                            .theme(theme.clone()),
                    ),
            ),
    );

    let legend_item = |handle: CanvasHandle, label: &'static str| {
        Row::new()
            .gap_small()
            .theme(theme.clone())
            .child(handle)
            .child(Text::new(label).sm().secondary().theme(theme.clone()))
    };

    let handle_legend = Row::new()
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(legend_item(
            CanvasHandle::anchor(false)
                .theme(theme.clone())
                .density(density),
            "Unselected Anchor ([])",
        ))
        .child(legend_item(
            CanvasHandle::anchor(true)
                .theme(theme.clone())
                .density(density),
            "Selected Anchor (■)",
        ))
        .child(legend_item(
            CanvasHandle::square()
                .active(true)
                .theme(theme.clone())
                .density(density),
            "Active Scale Handle",
        ))
        .child(legend_item(
            CanvasHandle::circle()
                .selected(false)
                .theme(theme.clone())
                .density(density),
            "Unselected Circle",
        ))
        .child(legend_item(
            CanvasHandle::circle()
                .selected(true)
                .theme(theme.clone())
                .density(density),
            "Rotation / Radius Circle",
        ));

    let path_pts = [
        point(px(32.0), px(92.0)),
        point(px(104.0), px(28.0)),
        point(px(188.0), px(96.0)),
        point(px(252.0), px(34.0)),
    ];
    let path_stroke = to_hsla(theme.handle.handle_color);
    let half_h = layout::SELECTION_HANDLE * 0.5;
    let mut path_stage = div()
        .relative()
        .w(px(280.0))
        .h(px(120.0))
        .rounded(px(theme.frame.radius(FrameTier::Medium)))
        .bg(to_hsla(theme.canvas.bg))
        .border_1()
        .border_color(to_hsla(theme.border))
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let mut pb = PathBuilder::stroke(px(2.0));
                    pb.move_to(point(o.x + path_pts[0].x, o.y + path_pts[0].y));
                    for p in &path_pts[1..] {
                        pb.line_to(point(o.x + p.x, o.y + p.y));
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, path_stroke);
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

    for (ix, pt) in path_pts.into_iter().enumerate() {
        let selected = app.state.selection_anchor_selected[ix];
        let v_anchor = cx.entity();
        path_stage = path_stage.child(
            div()
                .id(SharedString::from(format!("sel-anchor-{ix}")))
                .absolute()
                .left(pt.x - px(half_h))
                .top(pt.y - px(half_h))
                .w(px(layout::SELECTION_HANDLE))
                .h(px(layout::SELECTION_HANDLE))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    v_anchor.update(cx, |this, cx| {
                        this.state.selection_anchor_selected[ix] =
                            !this.state.selection_anchor_selected[ix];
                        this.state.island_last_action = SharedString::from(format!(
                            "Anchor #{ix}: {}",
                            if this.state.selection_anchor_selected[ix] {
                                "selected"
                            } else {
                                "unselected"
                            }
                        ));
                        cx.notify();
                    });
                })
                .child(
                    CanvasHandle::anchor(selected)
                        .theme(theme.clone())
                        .density(density),
                ),
        );
    }

    vec![
        component_header_card(StoryId::Selection, app, cx),
        section_card(
            "SelectionOverlay & SelectionMarquee",
            "Borderless canvas PathBuilder outline + 8 scale, rotation & 4 corner-radius handles",
            theme,
            density,
            Column::new()
                .fill()
                .gap_large()
                .theme(theme.clone())
                .child(controls)
                .child(
                    Row::new()
                        .wrap()
                        .gap_large()
                        .theme(theme.clone())
                        .child(selected_box)
                        .child(line_preview)
                        .child(marquee_box),
                ),
        ),
        section_card(
            "CanvasHandle States & Path Anchor Selection ([] / ■)",
            "Click any [] vertex on the path to toggle selected / unselected handle states",
            theme,
            density,
            Column::new()
                .fill()
                .gap_large()
                .theme(theme.clone())
                .child(handle_legend)
                .child(path_stage),
        ),
    ]
}

pub fn render_nodes(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    #[derive(Clone, Copy)]
    struct DemoObjSpec {
        name: &'static str,
        kind: &'static str,
        outputs: &'static [(&'static str, &'static str, SocketTypeUi, bool)],
        inputs: &'static [(&'static str, &'static str, SocketTypeUi, bool)],
    }

    const OBJ_SPECS: [DemoObjSpec; 3] = [
        DemoObjSpec {
            name: "Swatch Card",
            kind: "Color Token",
            outputs: &[
                ("corner_r", "Corner R", SocketTypeUi::Number, false),
                ("primary_color", "Primary", SocketTypeUi::Color, false),
                ("secondary_color", "Secondary", SocketTypeUi::Color, false),
                ("outline_path", "Outline Path", SocketTypeUi::Path, false),
                ("tag_text", "Tag Text", SocketTypeUi::Text, false),
                ("card_style", "Card Style", SocketTypeUi::Style, true),
            ],
            inputs: &[
                ("swatch_bg", "Background", SocketTypeUi::Color, false),
                ("label", "Caption", SocketTypeUi::Text, false),
                ("card_radius", "Radius", SocketTypeUi::Number, false),
            ],
        },
        DemoObjSpec {
            name: "Rectangle #2",
            kind: "Vector Shape",
            outputs: &[
                ("bounds_w", "Width", SocketTypeUi::Number, false),
                ("fill_out", "Fill Color", SocketTypeUi::Color, false),
                ("clip_out", "Shape Path", SocketTypeUi::Path, false),
                ("rect_style", "Shape Style", SocketTypeUi::Style, true),
            ],
            inputs: &[
                ("stroke_width", "Stroke Width", SocketTypeUi::Number, false),
                (
                    "corner_radius",
                    "Corner Radius",
                    SocketTypeUi::Number,
                    false,
                ),
                ("fill", "Fill Color", SocketTypeUi::Color, false),
                ("stroke_color", "Stroke Color", SocketTypeUi::Color, false),
                ("clip_mask", "Clip Mask", SocketTypeUi::Path, false),
                ("label_override", "Overlay Text", SocketTypeUi::Text, false),
                ("rect_style", "Shape Style", SocketTypeUi::Style, true),
            ],
        },
        DemoObjSpec {
            name: "Text Label",
            kind: "Typography",
            outputs: &[
                ("text_value", "String Content", SocketTypeUi::Text, false),
                ("ink_color", "Ink Color", SocketTypeUi::Color, false),
                ("font_size", "Font Size", SocketTypeUi::Number, false),
                ("text_style", "Text Style", SocketTypeUi::Style, true),
            ],
            inputs: &[
                ("content", "Text Content", SocketTypeUi::Text, false),
                ("text_color", "Ink Color", SocketTypeUi::Color, false),
                ("font_scale", "Scale Factor", SocketTypeUi::Number, false),
                ("path_warp", "Follow Path", SocketTypeUi::Path, false),
                ("text_style", "Text Style", SocketTypeUi::Style, true),
            ],
        },
    ];

    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let sizes = density.sizes();
    let stack_w = theme.node.socket_stack.width;
    let wires = &app.state.node_demo_wires;

    let obj_outputs: Vec<Vec<SocketDefUi>> = OBJ_SPECS
        .iter()
        .enumerate()
        .map(|(obj_ix, spec)| {
            spec.outputs
                .iter()
                .map(|(k, label, ty, multi)| {
                    let is_conn = wires
                        .iter()
                        .any(|w| w.source_obj == obj_ix && w.out_key.as_ref() == *k);
                    SocketDefUi::output(*k, *label, *ty)
                        .multi(*multi)
                        .connected(is_conn)
                })
                .collect()
        })
        .collect();

    let obj_inputs: Vec<Vec<SocketDefUi>> = OBJ_SPECS
        .iter()
        .enumerate()
        .map(|(obj_ix, spec)| {
            spec.inputs
                .iter()
                .map(|(k, label, ty, multi)| {
                    let is_conn = wires
                        .iter()
                        .any(|w| w.target_obj == obj_ix && w.in_key.as_ref() == *k);
                    SocketDefUi::input(*k, *label, *ty)
                        .multi(*multi)
                        .connected(is_conn)
                })
                .collect()
        })
        .collect();

    let quick_links: [(usize, &'static str, usize, &'static str, SocketTypeUi); 3] = [
        (0, "corner_r", 1, "stroke_width", SocketTypeUi::Number),
        (0, "primary_color", 1, "fill", SocketTypeUi::Color),
        (0, "outline_path", 1, "clip_mask", SocketTypeUi::Path),
    ];

    let any_connected = !wires.is_empty();
    let connected_count = wires.len();
    let flow = &app.state.node_demo_flow;
    let is_idle = matches!(flow, NodeConnectFlow::Idle);
    let is_carrying = flow.is_carrying();
    let is_cutting = app.state.node_demo_cut.is_some();
    let is_moving_node = app.state.node_demo_obj_drag.is_some();
    let moving_obj_idx = app.state.node_demo_obj_drag.as_ref().map(|d| d.obj_idx);

    let (flow_badge_text, flow_badge_color, flow_badge_filled): (String, Option<Color>, bool) =
        match flow {
            NodeConnectFlow::Idle => ("Command: idle".to_string(), None, false),
            NodeConnectFlow::PickingOutput { source } => (
                format!("get_socket({})", OBJ_SPECS[*source].name),
                Some(theme.accent),
                true,
            ),
            NodeConnectFlow::CarryingWire { out_label, ty, .. } => (
                format!("Carrying {out_label} ({}) → click target", ty.label()),
                Some(ty.color(theme)),
                true,
            ),
            NodeConnectFlow::PickingInput { target, ty, .. } => (
                format!("set_socket({}) [{}]", OBJ_SPECS[*target].name, ty.label()),
                Some(ty.color(theme)),
                true,
            ),
        };

    let mut flow_badge = Badge::new(flow_badge_text)
        .filled(flow_badge_filled)
        .theme(theme.clone())
        .density(density);
    if let Some(c) = flow_badge_color {
        flow_badge = flow_badge.color(c);
    }

    let mut controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Button::new("get_socket")
                .id("node-get-socket")
                .small()
                .primary()
                .icon("plug-connected")
                .on_click(bind0(cx, |this, _, cx| {
                    let src = this.state.node_demo_selected_obj;
                    this.state.node_demo_cut = None;
                    this.state.node_demo_hovered_wire = None;
                    this.state.node_demo_flow.open_output(src);
                    this.state.island_last_action = SharedString::from(format!(
                        "get_socket({}) → choose output value",
                        OBJ_SPECS[src].name
                    ));
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );

    if !is_idle {
        controls = controls.child(
            Button::new("Cancel")
                .id("node-flow-cancel")
                .small()
                .ghost()
                .icon("x")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.node_demo_flow.cancel();
                    this.state.node_demo_active_socket = None;
                    this.state.island_last_action = "Cancelled socket connection".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }

    for (ix, (src_o, out_k, dst_o, in_k, ty)) in quick_links.iter().copied().enumerate() {
        let is_on = wires.iter().any(|w| {
            w.source_obj == src_o
                && w.out_key.as_ref() == out_k
                && w.target_obj == dst_o
                && w.in_key.as_ref() == in_k
        });
        controls = controls.child(
            ToggleButton::new(
                SharedString::from(format!("node-link-toggle-{ix}")),
                ty.label(),
                is_on,
            )
            .small()
            .on_toggle(bind(cx, move |this, _, _, cx| {
                let added = this
                    .state
                    .toggle_node_demo_wire(src_o, out_k, dst_o, in_k, ty, false);
                this.state.island_fill_driven = !this.state.node_demo_wires.is_empty();
                this.state.node_demo_hovered_wire = None;
                this.state.island_last_action = SharedString::from(format!(
                    "{}: {}",
                    ty.label(),
                    if added { "connected" } else { "cut" }
                ));
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        );
    }

    controls = controls
        .child(
            Button::new(if any_connected {
                "Disconnect All"
            } else {
                "Reset Defaults (3)"
            })
            .id("node-toggle-all")
            .small()
            .on_click(bind0(cx, move |this, _, cx| {
                this.state.node_demo_flow = NodeConnectFlow::Idle;
                this.state.node_demo_active_socket = None;
                if this.state.node_demo_wires.is_empty() {
                    this.state.node_demo_wires =
                        crate::state::StoryState::default_node_demo_wires();
                    this.state.island_fill_driven = true;
                    this.state.island_last_action = "Connected 3 default wires".into();
                } else {
                    this.state.node_demo_wires.clear();
                    this.state.island_fill_driven = false;
                    this.state.node_demo_hovered_wire = None;
                    this.state.island_last_action = "Cut all wires (socket stacks hidden)".into();
                }
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        )
        .child(
            Switch::new("node-wire-dashed", app.state.island_wire_dashed)
                .label(if app.state.island_wire_dashed {
                    "WirePreview: Dashed"
                } else {
                    "WirePreview: Solid"
                })
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.island_wire_dashed = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Reset Layout")
                .id("node-reset-layout")
                .small()
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.node_demo_obj_positions =
                        crate::state::StoryState::default_node_demo_positions();
                    this.state.node_demo_obj_drag = None;
                    this.state.island_last_action = "Reset node layout".into();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(flow_badge)
        .child(
            Badge::new(format!("Wires: {connected_count}"))
                .icon("plug-connected")
                .filled(any_connected)
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(app.state.island_last_action.clone())
                .icon("info-circle")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    let picker_w = 220.0;
    let picker_h_for = |n: usize| -> f32 {
        2.0 + theme.frame.padding(FrameTier::Medium) * 2.0
            + theme.frame.gap(FrameTier::Medium) * n.saturating_sub(1) as f32
            + (n as f32) * sizes.list_row
    };
    let picker_max_h = picker_h_for(7);
    let stage_h = (picker_max_h + 36.0).max(380.0);

    let extra_h = (sizes.chip - 22.0).max(0.0) * 2.0;
    let obj_sizes: [gpui::Size<Pixels>; 3] = [
        size(px(188.0), px(148.0 + extra_h)),
        size(px(196.0), px(156.0 + extra_h)),
        size(px(184.0), px(144.0 + extra_h)),
    ];
    let obj_bounds: [Bounds<Pixels>; 3] = [
        Bounds::new(app.state.node_demo_obj_positions[0], obj_sizes[0]),
        Bounds::new(app.state.node_demo_obj_positions[1], obj_sizes[1]),
        Bounds::new(app.state.node_demo_obj_positions[2], obj_sizes[2]),
    ];

    let stage_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

    type RenderedWire = (usize, NodeDemoWire, Point<Pixels>, Point<Pixels>);
    let rendered_wires: Rc<Vec<RenderedWire>> = Rc::new(
        wires
            .iter()
            .enumerate()
            .filter_map(|(ix, w)| {
                let from = socket_wire_anchor_by_key_with_width(
                    obj_bounds[w.source_obj],
                    SocketDirectionUi::Output,
                    &obj_outputs[w.source_obj],
                    w.out_key.as_ref(),
                    stack_w,
                )?;
                let to = socket_wire_anchor_by_key_with_width(
                    obj_bounds[w.target_obj],
                    SocketDirectionUi::Input,
                    &obj_inputs[w.target_obj],
                    w.in_key.as_ref(),
                    stack_w,
                )?;
                Some((ix, w.clone(), from, to))
            })
            .collect(),
    );

    let cut_hit_indices: Vec<usize> = if let Some(cut) = app.state.node_demo_cut.as_ref() {
        rendered_wires
            .iter()
            .filter_map(|(ix, _, from, to)| cut.hits_wire(*from, *to).then_some(*ix))
            .collect()
    } else {
        Vec::new()
    };

    let tracker_bounds_cell = stage_bounds_cell.clone();
    let tracker_entity = cx.entity();
    let tracker_wires = rendered_wires.clone();
    let stage_tracker = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            tracker_bounds_cell.set(Some(bounds));
            if is_moving_node || is_carrying || is_cutting {
                window.set_window_cursor_style(if is_moving_node {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::Crosshair
                });
                let active = Rc::new(Cell::new(true));

                let move_active = active.clone();
                let move_entity = tracker_entity.clone();
                window.on_mouse_event::<MouseMoveEvent>(move |ev, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !move_active.get() {
                        return;
                    }
                    if is_moving_node && ev.pressed_button != Some(MouseButton::Left) {
                        move_active.set(false);
                        move_entity.update(cx, |this, cx| {
                            this.state.node_demo_obj_drag = None;
                            cx.notify();
                        });
                        return;
                    }
                    if is_cutting && ev.pressed_button.is_none() {
                        move_active.set(false);
                        move_entity.update(cx, |this, cx| {
                            this.state.node_demo_cut = None;
                            cx.notify();
                        });
                        return;
                    }
                    let local = point(
                        ev.position.x - bounds.origin.x,
                        ev.position.y - bounds.origin.y,
                    );
                    move_entity.update(cx, |this, cx| {
                        let mut changed = false;
                        if let Some(ref mut drag) = this.state.node_demo_obj_drag {
                            let obj_idx = drag.obj_idx;
                            let dx = local.x - drag.start_cursor.x;
                            let dy = local.y - drag.start_cursor.y;
                            if !drag.moved && dx.as_f32().hypot(dy.as_f32()) >= 3.0 {
                                drag.moved = true;
                            }
                            let pad_x = (stack_w * 0.5 + 6.0).max(12.0);
                            let pad_y = 10.0;
                            let max_x = (bounds.size.width.as_f32()
                                - obj_sizes[obj_idx].width.as_f32()
                                - pad_x)
                                .max(pad_x);
                            let max_y = (bounds.size.height.as_f32()
                                - obj_sizes[obj_idx].height.as_f32()
                                - pad_y)
                                .max(pad_y);
                            let next = point(
                                px((drag.start_origin.x.as_f32() + dx.as_f32())
                                    .clamp(pad_x, max_x)
                                    .round()),
                                px((drag.start_origin.y.as_f32() + dy.as_f32())
                                    .clamp(pad_y, max_y)
                                    .round()),
                            );
                            let old = this.state.node_demo_obj_positions[obj_idx];
                            if next != old {
                                this.state.node_demo_obj_positions[obj_idx] = next;
                                changed = true;
                            }
                        }
                        if this.state.node_demo_flow.update_cursor(local) {
                            changed = true;
                        }
                        if let Some(ref mut c) = this.state.node_demo_cut
                            && c.update(local)
                        {
                            changed = true;
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                    if is_moving_node || is_cutting {
                        cx.stop_propagation();
                    }
                });

                if is_moving_node || is_cutting {
                    let up_active = active;
                    let up_entity = tracker_entity;
                    let up_wires = tracker_wires;
                    window.on_mouse_event::<MouseUpEvent>(move |ev, phase, _, cx| {
                        if phase != DispatchPhase::Bubble || !up_active.get() {
                            return;
                        }
                        if is_moving_node {
                            if ev.button != MouseButton::Left {
                                return;
                            }
                            up_active.set(false);
                            up_entity.update(cx, |this, cx| {
                                if let Some(drag) = this.state.node_demo_obj_drag.take() {
                                    if drag.moved {
                                        let pos = this.state.node_demo_obj_positions[drag.obj_idx];
                                        this.state.island_last_action =
                                            SharedString::from(format!(
                                                "Moved {} to ({:.0}, {:.0})",
                                                OBJ_SPECS[drag.obj_idx].name,
                                                pos.x.as_f32(),
                                                pos.y.as_f32()
                                            ));
                                    } else if let Some((_, _, ty)) =
                                        this.state.node_demo_flow.pending_source()
                                    {
                                        match this.state.node_demo_flow.click_target(
                                            drag.obj_idx,
                                            !OBJ_SPECS[drag.obj_idx].inputs.is_empty(),
                                        ) {
                                            NodeFlowTargetAction::OpenedInputPicker => {
                                                this.state.island_last_action =
                                                    SharedString::from(format!(
                                                        "set_socket({}) → choose {} input",
                                                        OBJ_SPECS[drag.obj_idx].name,
                                                        ty.label()
                                                    ));
                                            }
                                            NodeFlowTargetAction::CancelledSameSource => {
                                                this.state.island_last_action =
                                                    "Cancelled wire (same object)".into();
                                            }
                                            _ => {}
                                        }
                                    }
                                    cx.notify();
                                }
                            });
                            return;
                        }
                        up_active.set(false);
                        let end = point(
                            ev.position.x - bounds.origin.x,
                            ev.position.y - bounds.origin.y,
                        );
                        up_entity.update(cx, |this, cx| {
                            if let Some(mut cut) = this.state.node_demo_cut.take() {
                                cut.update(end);
                                if cut.is_slash() {
                                    let to_remove: Vec<(usize, SharedString, usize, SharedString)> =
                                        up_wires
                                            .iter()
                                            .filter(|(_, _, from, to)| cut.hits_wire(*from, *to))
                                            .map(|(_, w, _, _)| {
                                                (
                                                    w.source_obj,
                                                    w.out_key.clone(),
                                                    w.target_obj,
                                                    w.in_key.clone(),
                                                )
                                            })
                                            .collect();
                                    let removed = to_remove.len();
                                    if removed > 0 {
                                        this.state.node_demo_wires.retain(|w| {
                                            !to_remove.iter().any(|(so, ok, to, ik)| {
                                                w.source_obj == *so
                                                    && w.out_key == *ok
                                                    && w.target_obj == *to
                                                    && w.in_key == *ik
                                            })
                                        });
                                    }
                                    this.state.node_demo_hovered_wire = None;
                                    this.state.island_fill_driven =
                                        !this.state.node_demo_wires.is_empty();
                                    this.state.island_last_action = if removed > 0 {
                                        SharedString::from(format!("Cut {removed} wire(s)"))
                                    } else {
                                        "Cut missed all wires".into()
                                    };
                                } else if let Some((_, hit_w, _, _)) =
                                    up_wires.iter().find(|(_, _, from, to)| {
                                        wire_hit_test(
                                            *from,
                                            *to,
                                            cut.start,
                                            px(WIRE_HIT_TOLERANCE_PX),
                                        )
                                    })
                                {
                                    this.state.node_demo_wires.retain(|w| {
                                        !(w.source_obj == hit_w.source_obj
                                            && w.out_key == hit_w.out_key
                                            && w.target_obj == hit_w.target_obj
                                            && w.in_key == hit_w.in_key)
                                    });
                                    this.state.node_demo_hovered_wire = None;
                                    this.state.island_fill_driven =
                                        !this.state.node_demo_wires.is_empty();
                                    this.state.island_last_action = SharedString::from(format!(
                                        "Cut wire: {} → {}",
                                        hit_w.out_key, hit_w.in_key
                                    ));
                                } else {
                                    this.state.node_demo_active_socket = None;
                                    this.state.node_demo_hovered_wire = None;
                                }
                                cx.notify();
                            }
                        });
                    });
                }
            }
        },
    )
    .absolute()
    .inset_0();

    let cell_left_cut = stage_bounds_cell.clone();
    let v_left_cut = cx.entity();
    let cell_right_cut = stage_bounds_cell.clone();
    let v_right_cut = cx.entity();
    let cell_hover = stage_bounds_cell.clone();
    let wires_hover = rendered_wires.clone();
    let v_hover = cx.entity();
    let v_leave = cx.entity();

    let mut unified_stage = div()
        .id("node-unified-stage")
        .relative()
        .w_full()
        .h(px(stage_h))
        .rounded(px(theme.frame.radius(FrameTier::Medium)))
        .bg(to_hsla(theme.canvas.bg))
        .border_1()
        .border_color(to_hsla(theme.border))
        .when(
            is_idle
                && !is_moving_node
                && (is_cutting || app.state.node_demo_hovered_wire.is_some()),
            |d| d.cursor(CursorStyle::Crosshair),
        )
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
            let local = match cell_left_cut.get() {
                Some(b) => point(ev.position.x - b.origin.x, ev.position.y - b.origin.y),
                None => point(px(0.0), px(0.0)),
            };
            v_left_cut.update(cx, |this, cx| {
                this.state.node_demo_obj_drag = None;
                if this.state.node_demo_flow.cancel() {
                    this.state.node_demo_active_socket = None;
                    this.state.island_last_action = "Cancelled connection flow".into();
                    cx.notify();
                    return;
                }
                this.state.node_demo_cut = Some(NodeWireCut::new(local));
                cx.notify();
            });
        })
        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
            let local = match cell_right_cut.get() {
                Some(b) => point(ev.position.x - b.origin.x, ev.position.y - b.origin.y),
                None => point(px(0.0), px(0.0)),
            };
            v_right_cut.update(cx, |this, cx| {
                this.state.node_demo_obj_drag = None;
                if this.state.node_demo_flow.cancel() {
                    this.state.node_demo_active_socket = None;
                    this.state.island_last_action = "Cancelled connection flow".into();
                    cx.notify();
                    return;
                }
                this.state.node_demo_cut = Some(NodeWireCut::new(local));
                cx.notify();
            });
        })
        .on_mouse_move(move |ev, _, cx| {
            if !is_idle || is_cutting || is_moving_node {
                return;
            }
            let Some(b) = cell_hover.get() else {
                return;
            };
            let local = point(ev.position.x - b.origin.x, ev.position.y - b.origin.y);
            let next_hovered = if obj_bounds.iter().any(|ob| ob.contains(&local)) {
                None
            } else {
                wires_hover
                    .iter()
                    .find(|(_, _, from, to)| {
                        wire_hit_test(*from, *to, local, px(WIRE_HIT_TOLERANCE_PX))
                    })
                    .map(|(ix, _, _, _)| *ix)
            };
            v_hover.update(cx, |this, cx| {
                let next_cursor = next_hovered.map(|_| local);
                if this.state.node_demo_hovered_wire != next_hovered
                    || (next_hovered.is_some()
                        && this.state.node_demo_hovered_wire_cursor != next_cursor)
                {
                    this.state.node_demo_hovered_wire = next_hovered;
                    this.state.node_demo_hovered_wire_cursor = next_cursor;
                    cx.notify();
                }
            });
        })
        .on_hover(move |hovered, _, cx| {
            if !*hovered {
                v_leave.update(cx, |this, cx| {
                    if this.state.node_demo_hovered_wire.is_some()
                        || this.state.node_demo_hovered_wire_cursor.is_some()
                    {
                        this.state.node_demo_hovered_wire = None;
                        this.state.node_demo_hovered_wire_cursor = None;
                        cx.notify();
                    }
                });
            }
        })
        .child(stage_tracker);

    for (ix, w, from, to) in rendered_wires.iter() {
        let is_cut_hit = cut_hit_indices.contains(ix);
        let is_hover_hit = is_idle
            && !is_cutting
            && !is_moving_node
            && app.state.node_demo_hovered_wire == Some(*ix);
        unified_stage = unified_stage.child(
            WirePreview::new(*from, *to)
                .color(w.ty.color(theme))
                .dashed(app.state.island_wire_dashed)
                .cut_hover(is_hover_hit)
                .cut_slash_hit(is_cut_hit)
                .show_endpoints(false)
                .theme(theme.clone())
                .density(density),
        );
    }

    let wire_from_for = |source: usize, out_key: &str| -> Point<Pixels> {
        let src_b = obj_bounds[source];
        socket_wire_anchor_by_key_with_width(
            src_b,
            SocketDirectionUi::Output,
            &obj_outputs[source],
            out_key,
            stack_w,
        )
        .unwrap_or_else(|| point(src_b.right(), src_b.top() + src_b.size.height * 0.5))
    };

    match flow {
        NodeConnectFlow::CarryingWire {
            source,
            out_key,
            cursor,
            ty,
            ..
        } => {
            let from = wire_from_for(*source, out_key.as_ref());
            unified_stage = unified_stage.child(
                WirePreview::new(from, *cursor)
                    .color(ty.color(theme))
                    .dashed(true)
                    .show_endpoints(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        NodeConnectFlow::PickingInput {
            source,
            out_key,
            target,
            ty,
            ..
        } => {
            let from = wire_from_for(*source, out_key.as_ref());
            let dst_b = obj_bounds[*target];
            let anchor = point(dst_b.left(), dst_b.top() + dst_b.size.height * 0.5);
            unified_stage = unified_stage.child(
                WirePreview::new(from, anchor)
                    .color(ty.color(theme))
                    .dashed(true)
                    .show_endpoints(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        _ => {}
    }

    let mut node_order: Vec<usize> = (0..OBJ_SPECS.len()).collect();
    let top_ix = moving_obj_idx.unwrap_or(app.state.node_demo_selected_obj);
    node_order.sort_by_key(|&ix| usize::from(ix == top_ix));

    for &ix in &node_order {
        let spec = OBJ_SPECS[ix];
        let bounds = obj_bounds[ix];
        let latest_incoming = wires.iter().rfind(|w| w.target_obj == ix).map(|w| {
            let in_label = spec
                .inputs
                .iter()
                .find(|(k, _, _, _)| *k == w.in_key.as_ref())
                .map(|(_, l, _, _)| *l)
                .unwrap_or(w.in_key.as_ref());
            let out_label = OBJ_SPECS[w.source_obj]
                .outputs
                .iter()
                .find(|(k, _, _, _)| *k == w.out_key.as_ref())
                .map(|(_, l, _, _)| *l)
                .unwrap_or(w.out_key.as_ref());
            format!("{in_label} ← {out_label}")
        });

        let flow_state = flow.node_flow_state(ix, !spec.inputs.is_empty(), theme);

        let footer_hint: Option<&'static str> = match flow {
            NodeConnectFlow::PickingOutput { source } if *source == ix => Some("get_socket() open"),
            NodeConnectFlow::CarryingWire { source, .. } => {
                if *source == ix {
                    Some("Click to cancel wire")
                } else {
                    Some("Click → set_socket()")
                }
            }
            NodeConnectFlow::PickingInput { target, .. } if *target == ix => {
                Some("set_socket() open")
            }
            _ => None,
        };

        let middle_el: AnyElement = if let Some(ref driven_text) = latest_incoming {
            DrivenBadge::new(driven_text.clone())
                .theme(theme.clone())
                .density(density)
                .into_any_element()
        } else {
            Text::new(format!(
                "{} outputs · {} inputs",
                spec.outputs.len(),
                spec.inputs.len()
            ))
            .xs()
            .muted()
            .theme(theme.clone())
            .into_any_element()
        };

        let stage_cell_drag = stage_bounds_cell.clone();
        let v_title_drag = cx.entity();
        let v_edge_click = cx.entity();
        let v_obj_click = cx.entity();

        let mut card = NodeCard::new(
            SharedString::from(format!("story-canvas-obj-{ix}")),
            spec.name,
        )
        .width(bounds.size.width)
        .height(bounds.size.height)
        .selected(app.state.node_demo_selected_obj == ix)
        .dragging(moving_obj_idx == Some(ix))
        .flow_state(flow_state)
        .show_socket_overlay(false)
        .show_output_rail(true)
        .label_width(None)
        .on_header_drag_start(move |pos, _, cx| {
            let local = match stage_cell_drag.get() {
                Some(b) => point(pos.x - b.origin.x, pos.y - b.origin.y),
                None => point(px(0.0), px(0.0)),
            };
            v_title_drag.update(cx, |this, cx| {
                this.state.node_demo_cut = None;
                this.state.node_demo_hovered_wire = None;
                this.state.node_demo_selected_obj = ix;
                this.state.node_demo_obj_drag = Some(NodeObjDrag {
                    obj_idx: ix,
                    start_cursor: local,
                    start_origin: this.state.node_demo_obj_positions[ix],
                    moved: false,
                });
                cx.notify();
            });
        })
        .on_output_rail_click(move |_, cx| {
            v_edge_click.update(cx, |this, cx| {
                this.state.node_demo_cut = None;
                this.state.node_demo_hovered_wire = None;
                if let Some((_, _, ty)) = this.state.node_demo_flow.pending_source() {
                    if matches!(
                        this.state
                            .node_demo_flow
                            .click_target(ix, !OBJ_SPECS[ix].inputs.is_empty()),
                        NodeFlowTargetAction::OpenedInputPicker
                    ) {
                        this.state.node_demo_selected_obj = ix;
                        this.state.island_last_action = SharedString::from(format!(
                            "set_socket({}) → choose {} input",
                            OBJ_SPECS[ix].name,
                            ty.label()
                        ));
                    } else {
                        this.state.node_demo_flow.cancel();
                        this.state.island_last_action =
                            SharedString::from(format!("Closed {}", OBJ_SPECS[ix].name));
                    }
                } else {
                    let was_open = matches!(
                        this.state.node_demo_flow,
                        NodeConnectFlow::PickingOutput { source } if source == ix
                    );
                    this.state.node_demo_flow.toggle_output(ix);
                    if !was_open {
                        this.state.node_demo_selected_obj = ix;
                    }
                    this.state.island_last_action = SharedString::from(if was_open {
                        format!("Closed get_socket({})", OBJ_SPECS[ix].name)
                    } else {
                        format!("get_socket({}) → choose output value", OBJ_SPECS[ix].name)
                    });
                }
                cx.notify();
            });
        })
        .on_click(move |_, cx| {
            v_obj_click.update(cx, |this, cx| {
                this.state.node_demo_cut = None;
                this.state.node_demo_hovered_wire = None;
                if let Some((_, _, ty)) = this.state.node_demo_flow.pending_source()
                    && this.state.node_demo_flow.is_carrying()
                {
                    match this
                        .state
                        .node_demo_flow
                        .click_target(ix, !OBJ_SPECS[ix].inputs.is_empty())
                    {
                        NodeFlowTargetAction::OpenedInputPicker => {
                            this.state.node_demo_selected_obj = ix;
                            this.state.island_last_action = SharedString::from(format!(
                                "set_socket({}) → choose {} input",
                                OBJ_SPECS[ix].name,
                                ty.label()
                            ));
                        }
                        NodeFlowTargetAction::CancelledSameSource => {
                            this.state.island_last_action = "Cancelled wire (same object)".into();
                        }
                        _ => {}
                    }
                } else {
                    this.state.node_demo_selected_obj = ix;
                    this.state.node_demo_flow.cancel();
                    this.state.island_last_action =
                        SharedString::from(format!("Selected {}", OBJ_SPECS[ix].name));
                }
                cx.notify();
            });
        })
        .child(
            NodeField::custom(
                "kind",
                Text::new(spec.kind).xs().muted().theme(theme.clone()),
            )
            .stop_propagation(false),
        )
        .child(NodeField::custom("summary", middle_el).stop_propagation(false))
        .theme(theme.clone())
        .density(density);

        if let Some(hint) = footer_hint {
            card = card.footer(Text::new(hint).xs().muted().theme(theme.clone()));
        }

        unified_stage = unified_stage.child(
            div()
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .child(card),
        );

        let mut combined_sockets = obj_outputs[ix].clone();
        combined_sockets.extend(obj_inputs[ix].iter().cloned());

        let active_out = app
            .state
            .node_demo_active_socket
            .as_ref()
            .filter(|(o, d, _)| *o == ix && *d == SocketDirectionUi::Output)
            .map(|(_, _, k)| k.clone());
        let active_in = app
            .state
            .node_demo_active_socket
            .as_ref()
            .filter(|(o, d, _)| *o == ix && *d == SocketDirectionUi::Input)
            .map(|(_, _, k)| k.clone());

        let src_bounds = obj_bounds[ix];
        let stage_cell_stack = stage_bounds_cell.clone();
        let v_sock_down = cx.entity();
        let v_sock_click = cx.entity();
        let v_sock_rc = cx.entity();

        unified_stage = unified_stage.child(
            NodeSocketOverlay::from_bounds(
                SharedString::from(format!("story-node-overlay-{ix}")),
                src_bounds,
                combined_sockets,
            )
            .active_output(active_out)
            .active_input(active_in)
            .on_socket_down(move |dir, key, global_pos, _, cx| {
                if dir != SocketDirectionUi::Output {
                    return;
                }
                let (out_label, ty): (SharedString, SocketTypeUi) = OBJ_SPECS[ix]
                    .outputs
                    .iter()
                    .find(|(k, _, _, _)| *k == key.as_ref())
                    .map(|(_, l, t, _)| (SharedString::from(*l), *t))
                    .unwrap_or_else(|| (key.clone(), SocketTypeUi::Color));
                let local = match stage_cell_stack.get() {
                    Some(b) => point(global_pos.x - b.origin.x, global_pos.y - b.origin.y),
                    None => point(
                        src_bounds.right(),
                        src_bounds.top() + src_bounds.size.height * 0.5,
                    ),
                };
                v_sock_down.update(cx, |this, cx| {
                    this.state.node_demo_selected_obj = ix;
                    this.state.node_demo_active_socket = Some((ix, dir, key.clone()));
                    this.state.island_source_socket = key.clone();
                    this.state.node_demo_cut = None;
                    this.state.node_demo_hovered_wire = None;
                    this.state
                        .node_demo_flow
                        .start_carrying(ix, key, out_label.clone(), ty, local);
                    this.state.island_last_action = SharedString::from(format!(
                        "Carrying {}.{} ({}) → click target object",
                        OBJ_SPECS[ix].name,
                        out_label,
                        ty.label()
                    ));
                    cx.notify();
                });
            })
            .on_socket_click(move |dir, key, _, cx| {
                v_sock_click.update(cx, |this, cx| {
                    if dir == SocketDirectionUi::Input
                        && let NodeConnectFlow::CarryingWire {
                            source,
                            out_key,
                            out_label,
                            ty,
                            ..
                        } = this.state.node_demo_flow.clone()
                        && source != ix
                        && let Some((_, in_label, in_ty, in_multi)) = OBJ_SPECS[ix]
                            .inputs
                            .iter()
                            .find(|(k, _, _, _)| *k == key.as_ref())
                            .copied()
                    {
                        if in_ty == ty {
                            let added = this.state.connect_node_demo_wire(
                                source,
                                out_key,
                                ix,
                                key.clone(),
                                ty,
                                in_multi,
                            );
                            this.state.node_demo_flow.cancel();
                            this.state.node_demo_active_socket = Some((ix, dir, key.clone()));
                            this.state.island_target_socket = key;
                            this.state.island_fill_driven = true;
                            this.state.island_wire_dashed = false;
                            this.state.node_demo_hovered_wire = None;
                            this.state.island_last_action = SharedString::from(if added {
                                format!(
                                    "Connected {}.{} → {}.{}",
                                    OBJ_SPECS[source].name, out_label, OBJ_SPECS[ix].name, in_label
                                )
                            } else {
                                format!(
                                    "Already connected: {}.{} → {}.{}",
                                    OBJ_SPECS[source].name, out_label, OBJ_SPECS[ix].name, in_label
                                )
                            });
                        } else {
                            this.state.island_last_action = SharedString::from(format!(
                                "Incompatible: {in_label} needs {}, carrying {}",
                                in_ty.label(),
                                ty.label()
                            ));
                        }
                        cx.notify();
                        return;
                    }

                    if dir == SocketDirectionUi::Output
                        && matches!(
                            this.state.node_demo_flow,
                            NodeConnectFlow::CarryingWire { source, .. } if source == ix
                        )
                    {
                        return;
                    }

                    let dir_label = match dir {
                        SocketDirectionUi::Input => "input",
                        SocketDirectionUi::Output => "output",
                    };
                    this.state.node_demo_active_socket = Some((ix, dir, key.clone()));
                    this.state.island_last_action = SharedString::from(format!(
                        "Selected {}.{} ({dir_label})",
                        OBJ_SPECS[ix].name, key
                    ));
                    cx.notify();
                });
            })
            .on_socket_right_click(move |dir, key, _, cx| {
                v_sock_rc.update(cx, |this, cx| {
                    let removed = this
                        .state
                        .disconnect_node_demo_socket(ix, dir, key.as_ref());
                    this.state.node_demo_hovered_wire = None;
                    this.state.island_fill_driven = !this.state.node_demo_wires.is_empty();
                    this.state.island_last_action = SharedString::from(format!(
                        "Disconnected {removed} wire(s) from {}.{}",
                        OBJ_SPECS[ix].name, key
                    ));
                    cx.notify();
                });
            })
            .theme(theme.clone())
            .density(density),
        );
    }

    match flow.clone() {
        NodeConnectFlow::PickingOutput { source } => {
            let sockets = obj_outputs[source].clone();
            let popup_h = picker_h_for(sockets.len());
            let obj_b = obj_bounds[source];
            let picker_pos = socket_picker_position(
                obj_b,
                size(px(740.0), px(stage_h)),
                px(picker_w),
                px(popup_h),
                px(12.0),
            );
            let selected = sockets
                .iter()
                .any(|s| s.key == app.state.island_source_socket)
                .then(|| app.state.island_source_socket.clone());

            let stage_cell_pick = stage_bounds_cell.clone();
            let v_pick = cx.entity();

            let picker = SocketPicker::new("story-get-socket-picker", sockets)
                .width(px(picker_w))
                .selected_key(selected)
                .on_pick_down(move |key, global_pos, _, cx| {
                    let (out_label, ty): (SharedString, SocketTypeUi) = OBJ_SPECS[source]
                        .outputs
                        .iter()
                        .find(|(k, _, _, _)| *k == key.as_ref())
                        .map(|(_, l, t, _)| (SharedString::from(*l), *t))
                        .unwrap_or_else(|| (key.clone(), SocketTypeUi::Color));
                    let local = match stage_cell_pick.get() {
                        Some(b) => point(global_pos.x - b.origin.x, global_pos.y - b.origin.y),
                        None => point(obj_b.right(), obj_b.top() + obj_b.size.height * 0.5),
                    };
                    v_pick.update(cx, |this, cx| {
                        this.state.island_source_socket = key.clone();
                        this.state.node_demo_active_socket =
                            Some((source, SocketDirectionUi::Output, key.clone()));
                        this.state.node_demo_cut = None;
                        this.state.node_demo_hovered_wire = None;
                        this.state.node_demo_flow.start_carrying(
                            source,
                            key,
                            out_label.clone(),
                            ty,
                            local,
                        );
                        this.state.island_last_action = SharedString::from(format!(
                            "Carrying {}.{} ({}) → click target object",
                            OBJ_SPECS[source].name,
                            out_label,
                            ty.label()
                        ));
                        cx.notify();
                    });
                })
                .theme(theme.clone())
                .density(density);

            unified_stage = unified_stage.child(
                div()
                    .id("story-get-socket-popup")
                    .absolute()
                    .left(picker_pos.x)
                    .top(picker_pos.y)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(picker),
            );
        }
        NodeConnectFlow::PickingInput {
            source,
            out_key,
            out_label,
            ty,
            target,
        } => {
            let sockets = obj_inputs[target].clone();
            let popup_h = picker_h_for(sockets.len());
            let obj_b = obj_bounds[target];
            let picker_pos = socket_picker_position(
                obj_b,
                size(px(740.0), px(stage_h)),
                px(picker_w),
                px(popup_h),
                px(12.0),
            );
            let selected = sockets
                .iter()
                .any(|s| s.key == app.state.island_target_socket)
                .then(|| app.state.island_target_socket.clone());

            let v_set = cx.entity();
            let picker = SocketPicker::new("story-set-socket-picker", sockets)
                .width(px(picker_w))
                .filter_type(Some(ty))
                .highlight_compatible(true)
                .selected_key(selected)
                .on_pick(move |key, _, cx| {
                    let out_key_c = out_key.clone();
                    let out_label_c = out_label.clone();
                    v_set.update(cx, |this, cx| {
                        if let Some((_, in_label, in_ty, in_multi)) = OBJ_SPECS[target]
                            .inputs
                            .iter()
                            .find(|(k, _, _, _)| *k == key.as_ref())
                            .copied()
                        {
                            if in_ty == ty {
                                let added = this.state.connect_node_demo_wire(
                                    source,
                                    out_key_c,
                                    target,
                                    key.clone(),
                                    ty,
                                    in_multi,
                                );
                                this.state.node_demo_flow.cancel();
                                this.state.node_demo_active_socket =
                                    Some((target, SocketDirectionUi::Input, key.clone()));
                                this.state.island_target_socket = key;
                                this.state.island_fill_driven = true;
                                this.state.island_wire_dashed = false;
                                this.state.node_demo_hovered_wire = None;
                                this.state.island_last_action = SharedString::from(if added {
                                    format!(
                                        "Connected {}.{} → {}.{}",
                                        OBJ_SPECS[source].name,
                                        out_label_c,
                                        OBJ_SPECS[target].name,
                                        in_label
                                    )
                                } else {
                                    format!(
                                        "Already connected: {}.{} → {}.{}",
                                        OBJ_SPECS[source].name,
                                        out_label_c,
                                        OBJ_SPECS[target].name,
                                        in_label
                                    )
                                });
                            } else {
                                this.state.island_last_action = SharedString::from(format!(
                                    "Incompatible: {in_label} needs {}, carrying {}",
                                    in_ty.label(),
                                    ty.label()
                                ));
                            }
                            cx.notify();
                        }
                    });
                })
                .theme(theme.clone())
                .density(density);

            unified_stage = unified_stage.child(
                div()
                    .id("story-set-socket-popup")
                    .absolute()
                    .left(picker_pos.x)
                    .top(picker_pos.y)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(picker),
            );
        }
        NodeConnectFlow::Idle | NodeConnectFlow::CarryingWire { .. } => {}
    }

    if let Some((cut_start, cut_end)) = app
        .state
        .node_demo_cut
        .as_ref()
        .and_then(NodeWireCut::preview_segment)
    {
        unified_stage = unified_stage.child(
            WireCutOverlay::new(cut_start, cut_end)
                .theme(theme.clone())
                .density(density),
        );
    }

    if is_idle
        && !is_cutting
        && !is_moving_node
        && let Some(hovered_ix) = app.state.node_demo_hovered_wire
        && let Some((_, w, from, to)) = rendered_wires.iter().find(|(ix, _, _, _)| *ix == hovered_ix)
    {
        let from_socket = OBJ_SPECS[w.source_obj]
            .outputs
            .iter()
            .find(|(k, _, _, _)| *k == w.out_key.as_ref())
            .map(|(_, label, _, _)| *label)
            .unwrap_or(w.out_key.as_ref());
        let to_socket = OBJ_SPECS[w.target_obj]
            .inputs
            .iter()
            .find(|(k, _, _, _)| *k == w.in_key.as_ref())
            .map(|(_, label, _, _)| *label)
            .unwrap_or(w.in_key.as_ref());
        let wire_color = w.ty.color(theme);
        let stage_size = stage_bounds_cell
            .get()
            .map(|b| b.size)
            .unwrap_or_else(|| size(px(800.0), px(stage_h)));
        let safe = Bounds::new(point(px(8.0), px(8.0)), size(
            (stage_size.width - px(16.0)).max(px(0.0)),
            (stage_size.height - px(16.0)).max(px(0.0)),
        ));
        let cursor = app
            .state
            .node_demo_hovered_wire_cursor
            .unwrap_or_else(|| wire_bezier_point(*from, *to, 0.5));
        let placement = wire_tooltip_placement(
            cursor,
            stage_size,
            safe,
            wire_tooltip_height(theme, density),
        );
        let mut tip_wrap = div().absolute().top(placement.top);
        tip_wrap = match placement.horizontal {
            WireTooltipHorizontal::Left(x) => tip_wrap.left(x),
            WireTooltipHorizontal::Right(r) => tip_wrap.right(r),
        };
        unified_stage = unified_stage.child(
            tip_wrap.child(
                WireTooltip::new(
                    SharedString::from(format!("story-wire-tooltip-{hovered_ix}")),
                    from_socket,
                    to_socket,
                )
                .from_color(wire_color)
                .to_color(wire_color)
                .theme(theme.clone())
                .density(density),
            ),
        );
    }

    let mut type_legend = Row::new().wrap().gap_large().theme(theme.clone());
    for ty in SocketTypeUi::ALL {
        type_legend = type_legend.child(
            Badge::new(ty.label())
                .color(ty.color(theme))
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
    }

    let example_node_section = render_example_node_section(app, cx);

    vec![
        component_header_card(StoryId::Nodes, app, cx),
        section_card(
            "SocketPicker + SocketStack + WirePreview + DrivenBadge",
            "Drag node title to move · Click right edge of node (or get_socket) → pick output → click target → set_socket · Slash/click wire to cut",
            theme,
            density,
            Column::new()
                .fill()
                .gap_large()
                .theme(theme.clone())
                .child(controls)
                .child(unified_stage),
        ),
        example_node_section,
        section_card_controls(
            "SocketTypeUi Color Tokens (8 Types)",
            "Number · Text · Color · Image · Vec2 · Bool · Path · Style",
            theme,
            density,
            type_legend,
        ),
    ]
}

fn render_example_node_section(app: &StoryApp, cx: &mut Context<StoryApp>) -> AnyElement {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let driven_on = app.state.ex_node_driven;

    let example_controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Switch::new("ex-node-driven", driven_on)
                .label("Driven Inputs")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_driven = v;
                    this.state.ex_node_last_action = if v {
                        "Simulated driven input sockets".into()
                    } else {
                        "Cleared simulated driven sockets".into()
                    };
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("ex-node-collapsed", app.state.ex_node_collapsed)
                .label("Collapsed")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_collapsed = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Switch::new("ex-node-bypassed", app.state.ex_node_bypassed)
                .label("Bypassed")
                .on_toggle(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_bypassed = v;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Button::new("Reset All")
                .id("ex-node-reset-all")
                .small()
                .icon("arrow-back-up")
                .on_click(bind0(cx, |this, _, cx| {
                    this.state.reset_example_node();
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        )
        .child(
            Badge::new(app.state.ex_node_last_action.clone())
                .icon("info-circle")
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );

    let ex_sockets = vec![
        SocketDefUi::input("count", "Count", SocketTypeUi::Number).connected(driven_on),
        SocketDefUi::input("scale", "Scale", SocketTypeUi::Number).connected(driven_on),
        SocketDefUi::input("tint", "Tint Color", SocketTypeUi::Color).connected(driven_on),
        SocketDefUi::input("offset", "Offset", SocketTypeUi::Vec2).connected(driven_on),
        SocketDefUi::input("enabled", "Enabled", SocketTypeUi::Bool).connected(driven_on),
        SocketDefUi::output("result", "Result Image", SocketTypeUi::Image).connected(true),
        SocketDefUi::output("color_out", "Tint Color", SocketTypeUi::Color).connected(true),
    ];

    let blend_options = vec![
        DropdownOption::new("normal", "Normal").icon("circle"),
        DropdownOption::new("multiply", "Multiply").icon("blend-mode"),
        DropdownOption::new("screen", "Screen").icon("sparkles"),
        DropdownOption::new("overlay", "Overlay").icon("layers-subtract"),
    ];

    let seg_options = vec![
        SegmentedOption::new("Start"),
        SegmentedOption::new("Center"),
        SegmentedOption::new("End"),
    ];

    let extended_section = NodeField::section("extended", "Extended Inputs (Cat. 2)")
        .collapsed(app.state.ex_node_sec_extended_collapsed)
        .on_toggle(bind(cx, |this, c, _, cx| {
            this.state.ex_node_sec_extended_collapsed = c;
            cx.notify();
        }))
        .child(
            NodeField::range("range", app.state.ex_node_range, 0.0..=1.0)
                .label("Threshold")
                .min_gap(0.05)
                .default_value((0.2, 0.8))
                .on_change(bind(cx, |this, r, _, cx| {
                    this.state.ex_node_range = r;
                    this.state.ex_node_last_action =
                        SharedString::from(format!("Threshold: {:.2}..{:.2}", r.0, r.1));
                    cx.notify();
                })),
        )
        .child(
            NodeField::file_path("file", app.state.ex_node_file_path.clone())
                .label("Source File")
                .filters(vec![NodeFileFilter::new("Images", ["png", "jpg", "svg"])])
                .default_value("assets/sample.png")
                .focus_handle(app.state.ex_node_file_focus.clone())
                .on_change(bind(cx, |this, p, _, cx| {
                    this.state.ex_node_file_path = p;
                    cx.notify();
                }))
                .on_browse(bind0(cx, |this, _, cx| {
                    this.state.ex_node_last_action = "Browse file dialog triggered".into();
                    cx.notify();
                }))
                .on_reload(bind0(cx, |this, _, cx| {
                    this.state.ex_node_last_action =
                        SharedString::from(format!("Reloaded {}", this.state.ex_node_file_path));
                    cx.notify();
                })),
        )
        .child(
            NodeField::matrix("kernel", 3, 3, app.state.ex_node_matrix.clone())
                .label("3×3 Kernel")
                .step(0.5)
                .precision(1)
                .default_value([0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0])
                .on_change(bind(cx, |this, m, _, cx| {
                    this.state.ex_node_matrix = m;
                    this.state.ex_node_last_action = "Updated 3×3 kernel".into();
                    cx.notify();
                })),
        );

    let feedback_section = NodeField::section("feedback", "Display & Feedback (Cat. 3)")
        .collapsed(app.state.ex_node_sec_feedback_collapsed)
        .on_toggle(bind(cx, |this, c, _, cx| {
            this.state.ex_node_sec_feedback_collapsed = c;
            cx.notify();
        }))
        .child(
            NodeField::display("hex_out", app.state.ex_node_color.to_hex())
                .label("Output Hex")
                .socket_type(SocketTypeUi::Color)
                .copyable(true)
                .on_copy(bind(cx, |this, val, _, cx| {
                    this.state.ex_node_last_action = SharedString::from(format!("Copied {val}"));
                    cx.notify();
                })),
        )
        .child(
            NodeField::preview(
                "preview",
                FillPreview::new(app.state.ex_node_color)
                    .fill_size()
                    .bordered(false)
                    .theme(theme.clone())
                    .density(density),
            )
            .label("Tint Preview")
            .height(px(52.0))
            .checkerboard(true),
        )
        .child(NodeField::progress("bake", app.state.ex_node_progress).label("Bake Progress"))
        .child(NodeField::status(
            "status",
            if driven_on {
                NodeStatusKind::Driven
            } else {
                NodeStatusKind::Success
            },
            if driven_on {
                "5 sockets driven by graph"
            } else {
                "All 20 sub-components active"
            },
        ));

    let v_ex_sock = cx.entity();
    let example_card = NodeCard::new("example-node-card", "Example Node")
        .subtitle("All 20 Fields")
        .icon("cube")
        .width(px(304.0))
        .collapsed(app.state.ex_node_collapsed)
        .bypassed(app.state.ex_node_bypassed)
        .sockets(ex_sockets)
        .driven_source("count", "Math.Result")
        .driven_source("scale", "Slider.Value")
        .driven_source("tint", "Swatch.Primary")
        .driven_source("offset", "Layout.Center")
        .driven_source("enabled", "Gate.Output")
        .on_collapse_toggle(bind(cx, |this, c, _, cx| {
            this.state.ex_node_collapsed = c;
            cx.notify();
        }))
        .on_output_rail_click(bind0(cx, |this, _, cx| {
            this.state.ex_node_last_action = "Clicked Example Node get_socket() rail".into();
            cx.notify();
        }))
        .on_socket_click(move |dir, key, _, cx| {
            v_ex_sock.update(cx, |this, cx| {
                this.state.ex_node_last_action =
                    SharedString::from(format!("Clicked {:?} socket '{}'", dir, key));
                cx.notify();
            });
        })
        .child(
            NodeField::button(
                "trigger",
                format!("Run Action ({})", app.state.ex_node_clicks),
            )
            .primary()
            .icon("player-play")
            .tooltip("Execute node action")
            .on_click(bind0(cx, |this, _, cx| {
                this.state.ex_node_clicks += 1;
                this.state.ex_node_progress = ((this.state.ex_node_clicks as f32) * 0.15) % 1.01;
                this.state.ex_node_last_action =
                    SharedString::from(format!("Triggered action #{}", this.state.ex_node_clicks));
                cx.notify();
            })),
        )
        .child(
            NodeField::int("count", app.state.ex_node_count, 0..=100)
                .label("Count")
                .default_value(10)
                .unit("x")
                .tooltip("Integer iteration count")
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_count = v;
                    this.state.ex_node_last_action = SharedString::from(format!("Count = {v}"));
                    cx.notify();
                })),
        )
        .child(
            NodeField::float("scale", app.state.ex_node_scale, -5.0..=5.0)
                .label("Scale")
                .default_value(1.0)
                .step(0.05)
                .precision(2)
                .signed(true)
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_scale = v;
                    this.state.ex_node_last_action = SharedString::from(format!("Scale = {v:.2}"));
                    cx.notify();
                })),
        )
        .child(
            NodeField::float("opacity", app.state.ex_node_opacity, 0.0..=1.0)
                .label("Opacity")
                .default_value(0.85)
                .slider(true)
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_opacity = v;
                    this.state.ex_node_progress = v;
                    cx.notify();
                })),
        )
        .child(
            NodeField::string("text", app.state.ex_node_text.clone())
                .label("Label")
                .default_value("Hello Duckx")
                .placeholder("Enter text…")
                .clearable(true)
                .focus_handle(app.state.ex_node_text_focus.clone())
                .on_change(bind(cx, |this, s, _, cx| {
                    this.state.ex_node_text = s;
                    cx.notify();
                })),
        )
        .child(
            NodeField::bool("enabled", app.state.ex_node_bool_switch)
                .label("Enabled")
                .default_value(true)
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_bool_switch = v;
                    cx.notify();
                })),
        )
        .child(
            NodeField::bool("preserve", app.state.ex_node_bool_check)
                .label("Preserve")
                .checkbox()
                .default_value(true)
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_bool_check = v;
                    cx.notify();
                })),
        )
        .child(
            NodeField::bool("invert", app.state.ex_node_bool_toggle)
                .label("Invert")
                .toggle_button()
                .icon("adjustments")
                .on_label("Inverted")
                .off_label("Normal")
                .on_change(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_bool_toggle = v;
                    cx.notify();
                })),
        )
        .child(
            NodeField::dropdown_options("mode", blend_options, app.state.ex_node_mode.clone())
                .label("Blend Mode")
                .default_value("multiply")
                .searchable(true)
                .clearable(true)
                .on_select(bind(cx, |this, val, _, cx| {
                    this.state.ex_node_mode = Some(val);
                    cx.notify();
                }))
                .on_clear(bind0(cx, |this, _, cx| {
                    this.state.ex_node_mode = None;
                    cx.notify();
                })),
        )
        .child(
            NodeField::color("tint", app.state.ex_node_color)
                .label("Tint Color")
                .default_value(theme.accent)
                .show_hex(true)
                .open(app.state.ex_node_color_open)
                .on_toggle_open(bind0(cx, |this, _, cx| {
                    this.state.ex_node_color_open = !this.state.ex_node_color_open;
                    cx.notify();
                }))
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.ex_node_color_open = false;
                    cx.notify();
                }))
                .on_change(bind(cx, |this, c, _, cx| {
                    this.state.ex_node_color = c;
                    cx.notify();
                })),
        )
        .child(
            NodeField::vec2("offset", app.state.ex_node_offset, -500.0..=500.0)
                .label("Offset")
                .axes(["X", "Y"])
                .show_axis_colors(true)
                .unit("px")
                .linkable(true)
                .linked(app.state.ex_node_offset_linked)
                .default_value([12.0, 24.0])
                .on_change_vec2(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_offset = v;
                    cx.notify();
                }))
                .on_toggle_link(bind(cx, |this, l, _, cx| {
                    this.state.ex_node_offset_linked = l;
                    cx.notify();
                })),
        )
        .child(
            NodeField::vec3("xyz", app.state.ex_node_xyz, -10.0..=10.0)
                .label("Vec3")
                .step(0.05)
                .precision(2)
                .on_change_vec3(bind(cx, |this, v, _, cx| {
                    this.state.ex_node_xyz = v;
                    cx.notify();
                })),
        )
        .child(
            NodeField::segmented("align", seg_options, app.state.ex_node_seg)
                .label("Align")
                .default_value(0)
                .on_select(bind(cx, |this, ix, _, cx| {
                    this.state.ex_node_seg = ix;
                    cx.notify();
                })),
        )
        .child(extended_section)
        .child(feedback_section)
        .child(
            NodeField::row("actions")
                .child(
                    NodeField::button("reset", "Reset")
                        .icon("arrow-back-up")
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.reset_example_node();
                            cx.notify();
                        })),
                )
                .child(
                    NodeField::button("apply", "Apply")
                        .primary()
                        .icon("check")
                        .on_click(bind0(cx, |this, _, cx| {
                            this.state.ex_node_last_action = "Applied Example Node state".into();
                            cx.notify();
                        })),
                ),
        )
        .child(NodeField::divider().label("Custom Slot"))
        .child(NodeField::custom(
            "custom_slot",
            Badge::new(format!(
                "Count={} · Scale={:.2} · Vec2=({:.0},{:.0})",
                app.state.ex_node_count,
                app.state.ex_node_scale,
                app.state.ex_node_offset[0],
                app.state.ex_node_offset[1],
            ))
            .mono()
            .theme(theme.clone())
            .density(density),
        ))
        .theme(theme.clone())
        .density(density);

    section_card(
        "Example Node (NodeCard + All 20 NodeField Sub-components)",
        "Item-Builder API · button, int, float, string, bool, dropdown, color, vector, segmented, range, file_path, matrix, display, preview, progress, status, section, row, divider & custom",
        theme,
        density,
        Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .child(example_controls)
            .child(
                div()
                    .w_full()
                    .p(px(theme.frame.padding(FrameTier::Large)))
                    .rounded(px(theme.frame.radius(FrameTier::Medium)))
                    .bg(to_hsla(theme.canvas.bg))
                    .border_1()
                    .border_color(to_hsla(theme.border))
                    .flex()
                    .justify_center()
                    .child(example_card),
            ),
    )
}

pub fn render_canvas_workspace(app: &StoryApp, cx: &mut Context<StoryApp>) -> Vec<AnyElement> {
    let theme = &app.state.theme;
    let density = app.state.effective_density();
    let mut shapes = Vec::new();
    let mut selections = Vec::new();
    for (id, x, y) in &app.state.canvas_marks {
        shapes.push(CanvasShape {
            id: id.clone(),
            origin: point(px(*x), px(*y)),
            size: size(px(140.0), px(88.0)),
            rotation_degrees: 0.0,
            corner_radius: px(theme.frame.radius_min),
            fill: theme.accent,
            stroke: Color::TRANSPARENT,
            stroke_width: px(0.0),
            stroke_dashed: false,
            dash_length: px(0.0),
            dash_gap: px(0.0),
            image: None,
            image_frame_index: 0,
            image_edge_pad: 0,
            color_palette: None,
            opacity: 1.0,
            loading: None,
            label: None,
            outline: None,
            strokes: Vec::new(),
            line: None,
            hit_mask: None,
            document: None,
            todo: None,
            scheduled_tasks: None,
            copy_files: None,
            ascii_artboard: None,
            comic_grid: None,
            shadow: false,
            flow: None,
            clip_masks: Vec::new(),
        });
        if app.state.canvas_selected.as_ref() == Some(id) {
            selections.push(CanvasSelection {
                id: id.clone(),
                origin: point(px(*x), px(*y)),
                size: size(px(140.0), px(88.0)),
                rotation_degrees: 0.0,
                resizable: true,
                rotatable: true,
                show_outline: true,
                line_endpoints: None,
            });
        }
    }

    let mut workspace = CanvasWorkspace::new("Untitled")
        .subtitle(app.state.canvas_banner.clone())
        .interactive_window_controls(false)
        .active_tool(app.state.canvas_tool.clone())
        .shapes(shapes)
        .selections(selections)
        .grid(Some(CanvasGrid::new(px(64.0), point(px(0.0), px(0.0)))))
        .can_undo(app.state.canvas_marks.len() > 1)
        .can_redo(!app.state.canvas_redo.is_empty())
        .on_undo(bind0(cx, |this, _, cx| {
            if this.state.canvas_marks.len() > 1 {
                let mark = this.state.canvas_marks.pop().expect("mark");
                if this.state.canvas_selected.as_ref() == Some(&mark.0) {
                    this.state.canvas_selected =
                        this.state.canvas_marks.last().map(|item| item.0.clone());
                }
                this.state.canvas_redo.push(mark);
            }
            cx.notify();
        }))
        .on_redo(bind0(cx, |this, _, cx| {
            if let Some(mark) = this.state.canvas_redo.pop() {
                this.state.canvas_selected = Some(mark.0.clone());
                this.state.canvas_marks.push(mark);
            }
            cx.notify();
        }))
        .on_new(bind0(cx, |this, _, cx| {
            this.state.canvas_open_modal_open = false;
            this.state.canvas_new_modal_open = true;
            this.state.canvas_banner = "New File".into();
            cx.notify();
        }))
        .on_open(bind0(cx, |this, _, cx| {
            this.state.canvas_new_modal_open = false;
            this.state.canvas_open_modal_open = true;
            this.state.canvas_banner = "Open".into();
            cx.notify();
        }))
        .on_open_recent(bind(cx, |this, id, _, cx| {
            this.state.canvas_banner = SharedString::from(format!("Opened recent: {id}"));
            cx.notify();
        }))
        .on_save(bind0(cx, |this, _, cx| {
            this.state.canvas_banner = "Save".into();
            cx.notify();
        }))
        .zoom(1.0)
        .on_zoom_reset(bind0(cx, |this, _, cx| {
            this.state.canvas_banner = "Zoom 100%".into();
            cx.notify();
        }))
        .on_tool(bind(cx, |this, id, _, cx| {
            this.state.canvas_tool = id;
            cx.notify();
        }))
        .on_pointer_down(bind(cx, |this, pointer: CanvasPointer, _, cx| {
            if this.state.canvas_tool.as_ref() == "rect" {
                let id = SharedString::from(format!("mark-{}", this.state.canvas_next));
                this.state.canvas_next += 1;
                this.state.canvas_marks.push((
                    id.clone(),
                    pointer.position.x.as_f32(),
                    pointer.position.y.as_f32(),
                ));
                this.state.canvas_redo.clear();
                this.state.canvas_selected = Some(id);
            } else if this.state.canvas_tool.as_ref() == "select" {
                let hit = hit_test_shapes(
                    pointer.position.x.as_f32(),
                    pointer.position.y.as_f32(),
                    &shapes_from_state(this),
                );
                this.state.canvas_selected = hit;
            }
            cx.notify();
        }))
        .theme(theme.clone())
        .density(density);
    if app.state.canvas_topbar_recent {
        workspace = workspace.recent_files([
            RecentDocumentEntry::new(
                "E:/Work/Boards/Architecture Board.duckx",
                "Architecture Board",
                "E:/Work/Boards/Architecture Board.duckx",
            ),
            RecentDocumentEntry::new(
                "E:/Work/Boards/Very Long Product Roadmap With Many Milestones.duckx",
                "Very Long Product Roadmap With Many Milestones",
                "E:/Work/Boards/Very Long Product Roadmap With Many Milestones.duckx",
            ),
            RecentDocumentEntry::new(
                "E:/Work/Boards/UI Kit.duckx",
                "UI Kit",
                "E:/Work/Boards/UI Kit.duckx",
            ),
            RecentDocumentEntry::new(
                "E:/Work/Boards/Wireframes.duckx",
                "Wireframes",
                "E:/Work/Boards/Wireframes.duckx",
            ),
            RecentDocumentEntry::new(
                "E:/Work/Boards/Release Notes.duckx",
                "Release Notes",
                "E:/Work/Boards/Release Notes.duckx",
            ),
            RecentDocumentEntry::new(
                "E:/Work/Boards/Sprint Plan.duckx",
                "Sprint Plan",
                "E:/Work/Boards/Sprint Plan.duckx",
            ),
        ]);
    }
    if app.state.canvas_selected.is_some() {
        match app.state.canvas_bar_mode {
            1 => {
                workspace = workspace.object_bar(
                    ObjectBar::new(app.state.island_object_bar.clone())
                        .id("canvas-story-docked-bar")
                        .theme(theme.clone())
                        .density(density),
                );
            }
            2 => {
                workspace = workspace
                    .object_bar(
                        ObjectBar::new(app.state.island_object_bar.clone())
                            .id("canvas-story-docked-bar")
                            .theme(theme.clone())
                            .density(density),
                    )
                    .follow_object_bar(
                        ObjectBar::empty()
                            .id("canvas-story-follow-bar")
                            .section([ObjectBarItem::badge("Follow").icon("square").filled(true)])
                            .section([
                                ObjectBarItem::icon_button("canvas-fl-dup", "copy")
                                    .tooltip("Duplicate"),
                                ObjectBarItem::icon_button("canvas-fl-del", "trash")
                                    .danger(true)
                                    .tooltip("Delete"),
                            ])
                            .theme(theme.clone())
                            .density(density),
                    );
            }
            _ => {
                workspace = workspace.follow_object_bar(
                    ObjectBar::new(app.state.island_object_bar.clone())
                        .id("canvas-story-follow-bar")
                        .theme(theme.clone())
                        .density(density),
                );
            }
        }
    }
    if app.state.canvas_new_modal_open {
        let sample_recent = [
            RecentDocumentEntry::new(
                "board",
                "Architecture Board.duckx",
                "E:/Work/Boards/Architecture Board.duckx",
            ),
            RecentDocumentEntry::new(
                "missing",
                "Old Sketch.duckx",
                "E:/Work/Archive/Old Sketch.duckx",
            )
            .missing(true),
        ];
        workspace = workspace.overlay(
            NewDocumentModal::new()
                .recent(sample_recent)
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.canvas_new_modal_open = false;
                    cx.notify();
                }))
                .on_new(bind0(cx, |this, _, cx| {
                    this.state.canvas_new_modal_open = false;
                    this.state.canvas_marks.clear();
                    this.state.canvas_redo.clear();
                    this.state.canvas_selected = None;
                    this.state.canvas_banner = "Started New Document".into();
                    cx.notify();
                }))
                .on_open_recent(bind(cx, |this, id, _, cx| {
                    this.state.canvas_new_modal_open = false;
                    this.state.canvas_banner = SharedString::from(format!("Opened recent: {id}"));
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    } else if app.state.canvas_open_modal_open {
        let sample_recent = [
            RecentDocumentEntry::new(
                "board",
                "Architecture Board.duckx",
                "E:/Work/Boards/Architecture Board.duckx",
            ),
            RecentDocumentEntry::new(
                "missing",
                "Old Sketch.duckx",
                "E:/Work/Archive/Old Sketch.duckx",
            )
            .missing(true),
        ];
        workspace = workspace.overlay(
            OpenDocumentModal::new()
                .recent(sample_recent)
                .on_close(bind0(cx, |this, _, cx| {
                    this.state.canvas_open_modal_open = false;
                    cx.notify();
                }))
                .on_open_disk(bind0(cx, |this, _, cx| {
                    this.state.canvas_open_modal_open = false;
                    this.state.canvas_banner = "Opened file dialog from disk".into();
                    cx.notify();
                }))
                .on_open_recent(bind(cx, |this, id, _, cx| {
                    this.state.canvas_open_modal_open = false;
                    this.state.canvas_banner = SharedString::from(format!("Opened recent: {id}"));
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    }
    let controls = Frame::medium()
        .transparent()
        .row()
        .wrap()
        .align_center()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("ObjectBar mode:")
                .sm()
                .secondary()
                .theme(theme.clone()),
        )
        .child(
            SegmentedControl::new(
                "canvas-bar-mode-seg",
                vec![
                    SegmentedOption::new("Follow"),
                    SegmentedOption::new("Docked"),
                    SegmentedOption::new("Both"),
                ],
                app.state.canvas_bar_mode,
            )
            .on_select(bind(cx, |this, ix: usize, _, cx| {
                this.state.canvas_bar_mode = ix;
                cx.notify();
            }))
            .theme(theme.clone())
            .density(density),
        )
        .child(
            Switch::new("canvas-topbar-recent-sw", app.state.canvas_topbar_recent)
                .label("Topbar recent")
                .on_toggle(bind(cx, |this, on: bool, _, cx| {
                    this.state.canvas_topbar_recent = on;
                    cx.notify();
                }))
                .theme(theme.clone())
                .density(density),
        );
    let stage = Column::new()
        .fill()
        .gap_medium()
        .theme(theme.clone())
        .child(controls)
        .child(div().w_full().h(px(520.0)).child(workspace));

    let inline_new_modals = Row::new()
        .align_center(false)
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            NewDocumentModal::new()
                .width(px(420.0))
                .backdrop(false)
                .recent([
                    RecentDocumentEntry::new(
                        "story-recovery",
                        "Untitled",
                        "Unsaved recovery from a previous session",
                    )
                    .badge("Recovery"),
                    RecentDocumentEntry::new(
                        "story-board",
                        "Design System.duckx",
                        "C:/Users/Duckx/Boards/Design System.duckx",
                    ),
                    RecentDocumentEntry::new(
                        "story-missing",
                        "Archived.duckx",
                        "C:/Users/Duckx/Archive/Archived.duckx",
                    )
                    .missing(true),
                ])
                .theme(theme.clone())
                .density(density),
        )
        .child(
            NewDocumentModal::new()
                .width(px(420.0))
                .backdrop(false)
                .theme(theme.clone())
                .density(density),
        );

    let inline_open_modals = Row::new()
        .align_center(false)
        .wrap()
        .gap_large()
        .theme(theme.clone())
        .child(
            OpenDocumentModal::new()
                .width(px(420.0))
                .backdrop(false)
                .recent([
                    RecentDocumentEntry::new(
                        "story-open-board",
                        "Design System.duckx",
                        "C:/Users/Duckx/Boards/Design System.duckx",
                    ),
                    RecentDocumentEntry::new(
                        "story-open-missing",
                        "Archived.duckx",
                        "C:/Users/Duckx/Archive/Archived.duckx",
                    )
                    .missing(true),
                ])
                .theme(theme.clone())
                .density(density),
        )
        .child(
            OpenDocumentModal::new()
                .width(px(420.0))
                .backdrop(false)
                .theme(theme.clone())
                .density(density),
        );

    vec![
        component_header_card(StoryId::CanvasWorkspace, app, cx),
        section_card(
            "Canvas page",
            "Select clicks a shape. Rectangle places one. Click New File or Open in the title strip to open NewDocumentModal / OpenDocumentModal.",
            theme,
            density,
            stage,
        ),
        section_card(
            "NewDocumentModal (Recent Files & Empty State)",
            "Inline modal previews for Light/Dark and Desktop/Touch token verification",
            theme,
            density,
            inline_new_modals,
        ),
        section_card(
            "OpenDocumentModal (Recent Files & Empty State)",
            "Inline modal previews for Light/Dark and Desktop/Touch token verification",
            theme,
            density,
            inline_open_modals,
        ),
    ]
}

fn shapes_from_state(app: &StoryApp) -> Vec<CanvasShape> {
    app.state
        .canvas_marks
        .iter()
        .map(|(id, x, y)| CanvasShape {
            id: id.clone(),
            origin: point(px(*x), px(*y)),
            size: size(px(140.0), px(88.0)),
            rotation_degrees: 0.0,
            corner_radius: px(0.0),
            fill: app.state.theme.accent,
            stroke: Color::TRANSPARENT,
            stroke_width: px(0.0),
            stroke_dashed: false,
            dash_length: px(0.0),
            dash_gap: px(0.0),
            image: None,
            image_frame_index: 0,
            image_edge_pad: 0,
            color_palette: None,
            opacity: 1.0,
            loading: None,
            label: None,
            outline: None,
            strokes: Vec::new(),
            line: None,
            hit_mask: None,
            document: None,
            todo: None,
            scheduled_tasks: None,
            copy_files: None,
            ascii_artboard: None,
            comic_grid: None,
            shadow: false,
            flow: None,
            clip_masks: Vec::new(),
        })
        .collect()
}
