//! Context-aware object toolbars for [`Editor`], built with [`ObjectBar`] and [`ObjectBarItem`].

use duckx_core::{
    ALL_BENTO_PATTERNS, ALL_COMIC_LAYOUT_PRESETS, AlignKind, AsciiArtboard, AsciiBannerFont,
    AsciiBoxStyle, AsciiExportFormat, AsciiFill, AsciiLayerKind, AsciiStroke, AsciiTextAlign,
    Bookmark, CodeBlock, ComicGrid, DistributeKind, DocumentTheme, Draw, EditorMode, Line,
    Markdown, MarkdownFormat, ObjectId, Payload, Rgba, StylePreset, StylePresetFamily, Text,
    TextAlign, ToolKind, is_clip_group, preset_swatch_look,
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, SharedString, Styled, div, prelude::*, px,
};
use std::sync::Arc;

use duckx_render::{FontFamilyInfo, RasterTextFont};
use gpui_duckx::{
    Button, Color, ColorFill, Column, Combobox, ConicGradient as UiConicGradient, Density,
    DiamondGradient as UiDiamondGradient, Divider, Dropdown, DropdownItem, DropdownOption,
    FillPreview, Frame, FrameTier, FreeformGradient as UiFreeformGradient,
    FreeformPoint as UiFreeformPoint, GradientSpread as UiGradientSpread,
    GradientStop as UiGradientStop, Icon, LinearGradient as UiLinearGradient, MONO_FONT_FAMILY,
    NumberInput, ObjectBar, ObjectBarColor, ObjectBarFollow, ObjectBarItem, ObjectBarPopover,
    PopoverPlacement, RadialGradient as UiRadialGradient, Row, Text as UiText, TextInput, TextSize,
    Theme, Tooltip, UI_FONT_FAMILY, chrome_layout, to_hsla,
};

use crate::comic::ComicEditTool;
use crate::editor::{
    AsciiEditTool, COPY_IMAGE_ICON, DEFAULT_STROKE, DrawToolMode, Editor, PathEditTool,
    PathPointTool, PathReshapeTool, StrokeDashTarget, StylePresetContextMenu, TextChrome,
    core_rgba, reveal_stroke, ui_color,
};
use crate::font_store::{is_font_favorite, save_font_favorites, toggle_font_favorite};
use crate::platform_host::GpuiTextMeasurer;
use crate::project::{project_selection_bounds, project_visual_bounds};

/// Transient UI state + persisted font catalog/favorites for the [`Editor::text_bar`] popover.
#[derive(Default)]
pub(crate) struct TextBarState {
    pub(crate) popover_open: bool,
    /// Fill, stroke, stroke width, and corner radius.
    pub(crate) background_open: bool,
    pub(crate) font_combobox_open: bool,
    pub(crate) weight_dropdown_open: bool,
    pub(crate) child_menu_closed_at: Option<std::time::Instant>,
    pub(crate) font_favorites: Vec<String>,
    pub(crate) font_catalog: Vec<FontFamilyInfo>,
}

impl TextBarState {
    pub(crate) fn load() -> Self {
        Self {
            popover_open: false,
            background_open: false,
            font_combobox_open: false,
            weight_dropdown_open: false,
            child_menu_closed_at: None,
            font_favorites: crate::font_store::load_font_favorites(),
            font_catalog: Vec::new(),
        }
    }

    pub(crate) fn ensure_catalog(&mut self, bundled_fonts: &[RasterTextFont]) {
        if self.font_catalog.is_empty()
            && let Ok(list) = duckx_render::list_font_families(bundled_fonts)
        {
            self.font_catalog = list;
        }
    }

    pub(crate) fn close_character_popover(&mut self) {
        self.popover_open = false;
        self.font_combobox_open = false;
        self.weight_dropdown_open = false;
        self.child_menu_closed_at = None;
    }

    pub(crate) fn close_popovers(&mut self) {
        self.close_character_popover();
        self.background_open = false;
    }

    pub(crate) fn reset(&mut self) {
        self.close_popovers();
    }
}

fn weight_label(w: u16) -> String {
    let name = match w {
        100 => "Thin",
        200 => "ExtraLight",
        300 => "Light",
        400 => "Regular",
        500 => "Medium",
        600 => "SemiBold",
        700 => "Bold",
        800 => "ExtraBold",
        900 => "Black",
        _ => "",
    };
    if name.is_empty() {
        w.to_string()
    } else {
        format!("{w} {name}")
    }
}

fn nearest_weight(weights: &[u16], target: f32) -> u16 {
    let t = target.round() as i32;
    weights
        .iter()
        .copied()
        .min_by_key(|&w| (i32::from(w) - t).abs())
        .unwrap_or(400)
}

const STYLE_PRESET_SWATCH_SIZE: f32 = 42.0;
const STYLE_PRESET_SWATCH_HOVER_PADDING: f32 = 3.0;
const STYLE_PRESET_VISIBLE_SWATCHES: f32 = 4.5;

#[derive(Clone, Copy)]
enum StrokeTarget {
    Path,
    Text,
    Draw,
    DrawTool,
    Line,
    Frame,
    Flow,
    FlowTool,
}

impl StrokeTarget {
    fn width_id(self) -> &'static str {
        match self {
            Self::Path => "path-stroke-width",
            Self::Text => "text-stroke-width",
            Self::Draw => "draw-stroke-width",
            Self::DrawTool => "draw-tool-stroke-width",
            Self::Line => "line-stroke-width",
            Self::Frame => "frame-stroke-width",
            Self::Flow => "flow-stroke-width",
            Self::FlowTool => "flow-tool-stroke-width",
        }
    }

    fn popover_id(self) -> &'static str {
        match self {
            Self::Path => "path-stroke-dash",
            Self::Text => "text-stroke-dash",
            Self::Draw => "draw-stroke-dash",
            Self::DrawTool => "draw-tool-stroke-dash",
            Self::Line => "line-stroke-dash",
            Self::Frame => "frame-stroke-dash",
            Self::Flow => "flow-stroke-dash",
            Self::FlowTool => "flow-tool-stroke-dash",
        }
    }

    fn dash_id(self) -> &'static str {
        match self {
            Self::Path => "path-dash",
            Self::Text => "text-dash",
            Self::Draw => "draw-dash",
            Self::DrawTool => "draw-tool-dash",
            Self::Line => "line-dash",
            Self::Frame => "frame-dash",
            Self::Flow => "flow-dash",
            Self::FlowTool => "flow-tool-dash",
        }
    }

    fn dash_length_id(self) -> &'static str {
        match self {
            Self::Path => "path-dash-length",
            Self::Text => "text-dash-length",
            Self::Draw => "draw-dash-length",
            Self::DrawTool => "draw-tool-dash-length",
            Self::Line => "line-dash-length",
            Self::Frame => "frame-dash-length",
            Self::Flow => "flow-dash-length",
            Self::FlowTool => "flow-tool-dash-length",
        }
    }

    fn dash_gap_id(self) -> &'static str {
        match self {
            Self::Path => "path-dash-gap",
            Self::Text => "text-dash-gap",
            Self::Draw => "draw-dash-gap",
            Self::DrawTool => "draw-tool-dash-gap",
            Self::Line => "line-dash-gap",
            Self::Frame => "frame-dash-gap",
            Self::Flow => "flow-dash-gap",
            Self::FlowTool => "flow-tool-dash-gap",
        }
    }

    fn max_width(self) -> f32 {
        match self {
            Self::Path | Self::Text => 64.0,
            Self::Draw | Self::DrawTool | Self::Line | Self::Frame => 255.0,
            Self::Flow | Self::FlowTool => 64.0,
        }
    }
}

struct StrokeFields {
    stroke_width: f32,
    border_dashed: bool,
    border_dash_length: f32,
    border_dash_gap: f32,
    stroke_align: Option<duckx_core::StrokeAlign>,
}

struct FlowBarParams<'a> {
    bar_id: &'static str,
    dash_target: StrokeDashTarget,
    stroke_target: StrokeTarget,
    color_chrome: TextChrome,
    mode: duckx_core::FlowAnchorMode,
    stroke: Rgba,
    stroke_width: f32,
    stroke_dashed: bool,
    stroke_dash_length: f32,
    stroke_dash_gap: f32,
    arrow_start: bool,
    arrow_end: bool,
    arrow_size_ratio: f32,
    selected_flow: Option<&'a duckx_core::Flow>,
}

impl Editor {
    fn active_object_bar_bounds(&self, id: ObjectId) -> Option<Bounds<Pixels>> {
        if self.session.context().mode() == EditorMode::EditPath
            && let Some(bounds) = self.active_point_drag_bounds(id)
        {
            return Some(bounds);
        }
        if self.session.context().mode() != EditorMode::EditPath
            && self.session.selection().len() > 1
        {
            return project_selection_bounds(&self.session);
        }
        project_visual_bounds(&self.session, id)
    }

    /// Builds the contextual [`ObjectBar`] for the active canvas selection, if any.
    pub(crate) fn active_object_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.flow.busy() {
            return None;
        }
        let id = self.session.context().selection().active()?;
        // Mixed-kind multi-select has no shared controls. Same-kind selection
        // keeps this bar so style edits apply to every selected object.
        if self.session.selection().len() > 1 && !self.selection_is_one_kind() {
            return None;
        }
        let tool = self.session.context().tool();
        // Node tool keeps the docked node bar and still shows this follow bar
        // for every non-node object, matching the Select tool.
        let select_like = matches!(tool, ToolKind::Select | ToolKind::Node);
        let bento_image_count = self.selected_image_ids_for_bento().len();
        let mut bar = match self.session.document().object_payload(id)? {
            Payload::Text(text) => self.text_bar(id, &text, theme, density, cx),
            Payload::Path(_)
                if select_like || self.session.context().mode() == EditorMode::EditPath =>
            {
                self.path_bar(theme, density, cx)
            }
            Payload::Draw(draw) if select_like || tool == ToolKind::Draw => {
                self.draw_bar(id, &draw, theme, density, cx)
            }
            Payload::Line(line)
                if select_like || matches!(tool, ToolKind::Line | ToolKind::Arrow) =>
            {
                self.line_bar(id, &line, theme, density, cx)
            }
            Payload::Flow(flow) if select_like || tool == ToolKind::Flow => {
                self.flow_bar(id, &flow, theme, density, cx)
            }
            Payload::Image(_) if select_like => {
                self.image_bar(id, bento_image_count, theme, density, cx)?
            }
            Payload::AnimatedImage(anim) if select_like => {
                self.animated_image_bar(id, &anim, theme, density, cx)?
            }
            Payload::Svg(svg) if select_like => self.svg_bar(id, &svg, theme, density, cx),
            Payload::CodeBlock(code) => self.code_bar(&code, theme, density, cx),
            Payload::Markdown(md) => self.markdown_bar(id, &md, theme, density, cx),
            Payload::Bookmark(bm) => self.bookmark_bar(&bm, theme, density, cx),
            Payload::ColorPalette(pal) => self.color_palette_bar(id, &pal, cx),
            Payload::PluginObject(obj) => self.plugin_object_bar(id, &obj, theme, density, cx),
            Payload::Frame(frame) => self.frame_bar(id, &frame, theme, density, cx),
            Payload::AsciiArtboard(ascii) => self.ascii_bar(&ascii, theme, density, cx),
            Payload::ComicGrid(grid) => self.comic_grid_bar(&grid, theme, density, cx),
            Payload::Group(_) if select_like => self.group_bar(id, theme, density, cx),
            Payload::Node(node)
                if node.kind() == duckx_core::NodeKind::Reroute
                    && select_like
                    && self.session.selection().len() == 1 =>
            {
                self.reroute_bar(id, theme, density, cx)
            }
            _ => return None,
        };
        if let Some(pull) = self.pull_socket_button(id, cx) {
            bar = bar.section([pull]);
        }
        if bento_image_count >= 2
            && !matches!(
                self.session.document().object_payload(id),
                Some(Payload::Image(_))
            )
            && select_like
        {
            bar = bar.section([self.bento_grid_item(cx)]);
        }
        let Some(anchor) = self.active_object_bar_bounds(id) else {
            return Some(bar);
        };
        let mut follow = ObjectBarFollow::new(anchor);
        if self.session.context().mode() == EditorMode::EditPath {
            follow = follow.top_gap(px(
                chrome_layout::SELECTION_HANDLE + theme.frame.gap(FrameTier::Medium)
            ));
        }
        Some(bar.follow_with(follow))
    }

    /// Whether the workspace is currently showing a top-docked (fixed) [`ObjectBar`].
    pub(crate) fn has_docked_object_bar(&self) -> bool {
        let tool = self.session.context().tool();
        matches!(tool, ToolKind::Node | ToolKind::Frame)
            || (tool == ToolKind::Draw && self.selected_draw_id().is_none())
            || (tool == ToolKind::Flow && self.selected_flow().is_none())
    }

    /// Top-docked [`ObjectBar`] when the Draw tool is active without a selected Draw layer.
    pub(crate) fn draw_tool_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.context().tool() != ToolKind::Draw || self.selected_draw_id().is_some() {
            return None;
        }
        let d = &self.styles.recent.draw_line;
        Some(self.build_draw_bar(
            "canvas-draw-tool-bar",
            StrokeDashTarget::DrawTool,
            StrokeTarget::DrawTool,
            TextChrome::DrawToolStroke,
            d.stroke,
            StrokeFields {
                stroke_width: d.stroke_width,
                border_dashed: d.stroke_dashed,
                border_dash_length: d.stroke_dash_length,
                border_dash_gap: d.stroke_dash_gap,
                stroke_align: None,
            },
            "Erase strokes after selecting a layer",
            theme,
            density,
            cx,
        ))
    }

    /// Fixed top-docked [`ObjectBar`] when the Frame tool is active.
    pub(crate) fn frame_tool_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.context().tool() != ToolKind::Frame {
            return None;
        }
        let view = cx.entity();
        Some(
            ObjectBar::empty()
                .id("canvas-frame-tool-bar")
                .section([ObjectBarItem::button("frame-append", "Append")
                    .icon("package-import")
                    .tooltip("Append")
                    .tooltip_description("Append containers from another .duckx file")
                    .on_click(move |window, cx| {
                        view.update(cx, |this, cx| this.append_frames_from_file(window, cx));
                    })])
                .theme(theme.clone())
                .density(density),
        )
    }

    fn draw_bar(
        &self,
        active_id: ObjectId,
        draw: &Draw,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        self.build_draw_bar(
            "canvas-draw-bar",
            StrokeDashTarget::Object(active_id),
            StrokeTarget::Draw,
            TextChrome::DrawStroke,
            draw.default_stroke,
            StrokeFields {
                stroke_width: draw.default_width,
                border_dashed: draw.default_dashed,
                border_dash_length: draw.default_dash_length,
                border_dash_gap: draw.default_dash_gap,
                stroke_align: None,
            },
            "Erase strokes on the selected layer",
            theme,
            density,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_draw_bar(
        &self,
        bar_id: &'static str,
        dash_target: StrokeDashTarget,
        stroke_target: StrokeTarget,
        color_chrome: TextChrome,
        stroke_color: Rgba,
        fields: StrokeFields,
        eraser_desc: &'static str,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let draw_active = self.session.context().tool() == ToolKind::Draw;
        let pen_selected = draw_active && self.draw_tool_mode == DrawToolMode::Pen;
        let eraser_selected = draw_active && self.draw_tool_mode == DrawToolMode::Eraser;

        let mode_btn = |id: &'static str,
                        icon: &'static str,
                        tip: &'static str,
                        desc: &'static str,
                        selected: bool,
                        mode: DrawToolMode| {
            let view = view.clone();
            ObjectBarItem::icon_button(id, icon)
                .selected(selected)
                .tooltip(tip)
                .tooltip_description(desc)
                .on_click(move |window, cx| {
                    view.update(cx, |this, cx| {
                        this.set_tool("draw", window, cx);
                        this.draw_tool_mode = mode;
                        cx.notify();
                    });
                })
        };

        ObjectBar::empty()
            .id(bar_id)
            .section([self.style_presets_item(StylePresetFamily::Line, cx)])
            .section([
                mode_btn(
                    "draw-pen",
                    "pencil",
                    "Pen",
                    "Draw freehand strokes",
                    pen_selected,
                    DrawToolMode::Pen,
                ),
                mode_btn(
                    "draw-eraser",
                    "eraser",
                    "Eraser",
                    eraser_desc,
                    eraser_selected,
                    DrawToolMode::Eraser,
                ),
            ])
            .section([self.toolbar_color("draw-stroke", "Stroke", color_chrome, stroke_color, cx)])
            .section([self.stroke_width_item(dash_target, stroke_target, fields, cx)])
            .theme(theme.clone())
            .density(density)
    }

    /// Top-docked [`ObjectBar`] when the Flow tool is active without a selected Flow.
    pub(crate) fn flow_tool_bar(
        &self,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.context().tool() != ToolKind::Flow || self.selected_flow().is_some() {
            return None;
        }
        let f = &self.styles.recent.flow;
        Some(self.build_flow_bar(
            FlowBarParams {
                bar_id: "canvas-flow-tool-bar",
                dash_target: StrokeDashTarget::FlowTool,
                stroke_target: StrokeTarget::FlowTool,
                color_chrome: TextChrome::FlowToolStroke,
                mode: self.flow.mode,
                stroke: f.stroke,
                stroke_width: f.stroke_width,
                stroke_dashed: f.stroke_dashed,
                stroke_dash_length: f.stroke_dash_length,
                stroke_dash_gap: f.stroke_dash_gap,
                arrow_start: f.arrow_start,
                arrow_end: f.arrow_end,
                arrow_size_ratio: f.arrow_size_ratio,
                selected_flow: None,
            },
            theme,
            density,
            cx,
        ))
    }

    fn flow_bar(
        &self,
        id: ObjectId,
        flow: &duckx_core::Flow,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let mode = flow
            .start
            .anchor()
            .or_else(|| flow.end.anchor())
            .map(|anchor| anchor.mode())
            .unwrap_or(self.flow.mode);
        self.build_flow_bar(
            FlowBarParams {
                bar_id: "canvas-flow-bar",
                dash_target: StrokeDashTarget::Object(id),
                stroke_target: StrokeTarget::Flow,
                color_chrome: TextChrome::FlowStroke,
                mode,
                stroke: flow.stroke,
                stroke_width: flow.stroke_width,
                stroke_dashed: flow.stroke_dashed,
                stroke_dash_length: flow.stroke_dash_length,
                stroke_dash_gap: flow.stroke_dash_gap,
                arrow_start: flow.arrow_start,
                arrow_end: flow.arrow_end,
                arrow_size_ratio: flow.arrow_size_ratio,
                selected_flow: Some(flow),
            },
            theme,
            density,
            cx,
        )
    }

    fn build_flow_bar(
        &self,
        params: FlowBarParams<'_>,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let is_selected_flow = params.selected_flow.is_some();
        let has_arrows = params.arrow_start || params.arrow_end;

        let mode_btn = |btn_id: &'static str,
                        label: &'static str,
                        tip: &'static str,
                        target_mode: duckx_core::FlowAnchorMode| {
            let view = view.clone();
            ObjectBarItem::button(btn_id, label)
                .selected(params.mode == target_mode)
                .tooltip(tip)
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.flow.mode = target_mode;
                        if is_selected_flow {
                            this.edit_selected_flow(cx, |flow, resolved| {
                                flow.set_anchor_mode(target_mode, resolved)
                            });
                        } else {
                            cx.notify();
                        }
                    });
                })
        };

        let mut bar = ObjectBar::empty()
            .id(params.bar_id)
            .section_with(|g| {
                g.item(self.style_presets_item(StylePresetFamily::Line, cx))
                    .item(self.toolbar_color(
                        if is_selected_flow {
                            "flow-stroke"
                        } else {
                            "flow-tool-stroke"
                        },
                        "Stroke",
                        params.color_chrome,
                        params.stroke,
                        cx,
                    ))
            })
            .section([self.stroke_width_item(
                params.dash_target,
                params.stroke_target,
                StrokeFields {
                    stroke_width: params.stroke_width,
                    border_dashed: params.stroke_dashed,
                    border_dash_length: params.stroke_dash_length,
                    border_dash_gap: params.stroke_dash_gap,
                    stroke_align: None,
                },
                cx,
            )])
            .section_with(|g| {
                g.item(
                    ObjectBarItem::icon_button(
                        if is_selected_flow {
                            "flow-arrow-start"
                        } else {
                            "flow-tool-arrow-start"
                        },
                        "arrow-left",
                    )
                    .selected(params.arrow_start)
                    .tooltip("Start arrowhead")
                    .tooltip_description("Toggle arrowhead at start endpoint")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if is_selected_flow {
                                    this.edit_selected_flow(cx, |flow, _| {
                                        flow.arrow_start = !flow.arrow_start
                                    });
                                } else {
                                    this.edit_flow_tool_recent_style(cx, |f| {
                                        f.arrow_start = !f.arrow_start;
                                    });
                                }
                            });
                        }
                    }),
                )
                .item(
                    ObjectBarItem::icon_button(
                        if is_selected_flow {
                            "flow-arrow-end"
                        } else {
                            "flow-tool-arrow-end"
                        },
                        "arrow-right",
                    )
                    .selected(params.arrow_end)
                    .tooltip("End arrowhead")
                    .tooltip_description("Toggle arrowhead at end endpoint")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if is_selected_flow {
                                    this.edit_selected_flow(cx, |flow, _| {
                                        flow.arrow_end = !flow.arrow_end
                                    });
                                } else {
                                    this.edit_flow_tool_recent_style(cx, |f| {
                                        f.arrow_end = !f.arrow_end;
                                    });
                                }
                            });
                        }
                    }),
                )
                .item(
                    ObjectBarItem::number(
                        if is_selected_flow {
                            "flow-arrow-ratio"
                        } else {
                            "flow-tool-arrow-ratio"
                        },
                        params.arrow_size_ratio,
                        Line::MIN_ARROW_SIZE_RATIO..=Line::MAX_ARROW_SIZE_RATIO,
                    )
                    .step(0.5)
                    .precision(1)
                    .icon("triangle")
                    .tooltip("Arrowhead size")
                    .tooltip_description(if has_arrows {
                        "Multiplier relative to stroke width"
                    } else {
                        "Enable a start or end arrowhead first"
                    })
                    .disabled(!has_arrows)
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                if is_selected_flow {
                                    this.edit_selected_flow(cx, |flow, _| {
                                        flow.set_arrow_size_ratio(value)
                                    });
                                } else {
                                    this.edit_flow_tool_recent_style(cx, |f| {
                                        f.arrow_size_ratio = value.clamp(
                                            Line::MIN_ARROW_SIZE_RATIO,
                                            Line::MAX_ARROW_SIZE_RATIO,
                                        );
                                    });
                                }
                            });
                        }
                    }),
                )
            })
            .section([
                mode_btn(
                    "flow-mode-free",
                    "Free",
                    "Free edge point",
                    duckx_core::FlowAnchorMode::Free,
                ),
                mode_btn(
                    "flow-mode-4",
                    "4",
                    "Four directions",
                    duckx_core::FlowAnchorMode::Four,
                ),
                mode_btn(
                    "flow-mode-8",
                    "8",
                    "Eight directions",
                    duckx_core::FlowAnchorMode::Eight,
                ),
            ]);

        if let Some(flow) = params.selected_flow {
            let has_pointer = flow.start.pointer().is_some() || flow.end.pointer().is_some();
            let flow_label = flow.label.as_deref().map(str::to_string);
            let has_label = flow_label.is_some();
            let flow_note = flow
                .end
                .pointer()
                .or_else(|| flow.start.pointer())
                .and_then(|pointer| pointer.note.as_deref())
                .map(str::to_string);
            let has_note = flow_note.is_some();
            let label_open = self.flow.label_open;
            let note_open = self.flow.note_open;
            let label_draft = self.flow.label_draft.clone();
            let note_draft = self.flow.note_draft.clone();
            let label_focus = self.flow.label_focus.clone();
            let note_focus = self.flow.note_focus.clone();

            let label_popover = ObjectBarItem::popover("flow-label", "tag")
                .selected(label_open || has_label)
                .tooltip("Label")
                .tooltip_description(flow_label.as_deref().unwrap_or("Add relationship label"))
                .open(label_open)
                .placement(PopoverPlacement::BottomLeft)
                .width(px(260.0))
                .row()
                .align_center()
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            if this.flow.label_open {
                                this.cancel_flow_label(window, cx);
                            } else {
                                this.open_flow_label(window, cx);
                            }
                        });
                    }
                })
                .on_close({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.cancel_flow_label(window, cx);
                        });
                    }
                })
                .content({
                    let view = view.clone();
                    move |theme, density| {
                        let mut row = Row::new()
                            .gap_medium()
                            .fill()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                div().flex_1().min_w(px(0.0)).child(
                                    TextInput::new("flow-label-input", label_draft.clone())
                                        .icon("tag")
                                        .placeholder("Relationship, e.g. calls")
                                        .compact()
                                        .focus_handle(label_focus.clone())
                                        .select_all_on_focus(true)
                                        .on_change({
                                            let view = view.clone();
                                            move |next, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.flow.label_draft = next;
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .on_submit({
                                            let view = view.clone();
                                            move |_, window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.commit_flow_label(window, cx);
                                                });
                                            }
                                        })
                                        .on_escape({
                                            let view = view.clone();
                                            move |window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.cancel_flow_label(window, cx);
                                                });
                                            }
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                            );
                        if has_label {
                            row = row.child(
                                Button::icon_square("trash")
                                    .id("flow-label-clear")
                                    .small()
                                    .ghost()
                                    .danger(true)
                                    .tooltip("Clear label")
                                    .on_click({
                                        let view = view.clone();
                                        move |window, cx| {
                                            view.update(cx, |this, cx| {
                                                this.clear_flow_label(window, cx);
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            );
                        }
                        row = row.child(
                            Button::icon_square("check")
                                .id("flow-label-save")
                                .small()
                                .ghost()
                                .tooltip("Save label")
                                .on_click({
                                    let view = view.clone();
                                    move |window, cx| {
                                        view.update(cx, |this, cx| {
                                            this.commit_flow_label(window, cx);
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        );
                        row.into_any_element()
                    }
                });

            let note_popover = ObjectBarItem::popover("flow-note", "message")
                .visible(has_pointer)
                .selected(note_open || has_note)
                .tooltip("Pointer note")
                .tooltip_description(
                    flow_note
                        .as_deref()
                        .unwrap_or("Describe what the pointer shows"),
                )
                .open(note_open)
                .placement(PopoverPlacement::BottomLeft)
                .width(px(260.0))
                .row()
                .align_center()
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            if this.flow.note_open {
                                this.cancel_flow_note(window, cx);
                            } else {
                                this.open_flow_note(window, cx);
                            }
                        });
                    }
                })
                .on_close({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.cancel_flow_note(window, cx);
                        });
                    }
                })
                .content({
                    let view = view.clone();
                    move |theme, density| {
                        let mut row = Row::new()
                            .gap_medium()
                            .fill()
                            .theme(theme.clone())
                            .density(density)
                            .child(
                                div().flex_1().min_w(px(0.0)).child(
                                    TextInput::new("flow-note-input", note_draft.clone())
                                        .icon("message")
                                        .placeholder("What the pointer shows")
                                        .compact()
                                        .focus_handle(note_focus.clone())
                                        .select_all_on_focus(true)
                                        .on_change({
                                            let view = view.clone();
                                            move |next, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.flow.note_draft = next;
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .on_submit({
                                            let view = view.clone();
                                            move |_, window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.commit_flow_note(window, cx);
                                                });
                                            }
                                        })
                                        .on_escape({
                                            let view = view.clone();
                                            move |window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.cancel_flow_note(window, cx);
                                                });
                                            }
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                            );
                        if has_note {
                            row = row.child(
                                Button::icon_square("trash")
                                    .id("flow-note-clear")
                                    .small()
                                    .ghost()
                                    .danger(true)
                                    .tooltip("Clear note")
                                    .on_click({
                                        let view = view.clone();
                                        move |window, cx| {
                                            view.update(cx, |this, cx| {
                                                this.clear_flow_note(window, cx);
                                            });
                                        }
                                    })
                                    .theme(theme.clone())
                                    .density(density),
                            );
                        }
                        row = row.child(
                            Button::icon_square("check")
                                .id("flow-note-save")
                                .small()
                                .ghost()
                                .tooltip("Save note")
                                .on_click({
                                    let view = view.clone();
                                    move |window, cx| {
                                        view.update(cx, |this, cx| {
                                            this.commit_flow_note(window, cx);
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        );
                        row.into_any_element()
                    }
                });

            bar = bar.section([label_popover, note_popover]);
        }

        bar.theme(theme.clone()).density(density)
    }

    fn line_bar(
        &self,
        active_id: ObjectId,
        line: &Line,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let has_arrows = line.arrow_start || line.arrow_end;

        ObjectBar::empty()
            .id("canvas-line-bar")
            .section_with(|g| {
                g.item(self.style_presets_item(StylePresetFamily::Line, cx))
                    .item(self.toolbar_color(
                        "line-stroke",
                        "Stroke",
                        TextChrome::LineStroke,
                        line.stroke,
                        cx,
                    ))
            })
            .section([self.stroke_width_item(
                StrokeDashTarget::Object(active_id),
                StrokeTarget::Line,
                StrokeFields {
                    stroke_width: line.stroke_width,
                    border_dashed: line.stroke_dashed,
                    border_dash_length: line.stroke_dash_length,
                    border_dash_gap: line.stroke_dash_gap,
                    stroke_align: None,
                },
                cx,
            )])
            .section_with(|g| {
                g.item(
                    ObjectBarItem::icon_button("line-arrow-start", "arrow-left")
                        .selected(line.arrow_start)
                        .tooltip("Start arrowhead")
                        .tooltip_description("Toggle arrowhead at start endpoint")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.edit_line_style(cx, |line| {
                                        line.arrow_start = !line.arrow_start;
                                    });
                                });
                            }
                        }),
                )
                .item(
                    ObjectBarItem::icon_button("line-arrow-end", "arrow-right")
                        .selected(line.arrow_end)
                        .tooltip("End arrowhead")
                        .tooltip_description("Toggle arrowhead at end endpoint")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.edit_line_style(cx, |line| {
                                        line.arrow_end = !line.arrow_end;
                                    });
                                });
                            }
                        }),
                )
                .item(
                    ObjectBarItem::number(
                        "line-arrow-ratio",
                        line.arrow_size_ratio,
                        Line::MIN_ARROW_SIZE_RATIO..=Line::MAX_ARROW_SIZE_RATIO,
                    )
                    .step(0.5)
                    .precision(1)
                    .icon("triangle")
                    .tooltip("Arrowhead size")
                    .tooltip_description(if has_arrows {
                        "Multiplier relative to stroke width"
                    } else {
                        "Enable a start or end arrowhead first"
                    })
                    .disabled(!has_arrows)
                    .on_change({
                        let view = view;
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_line_style(cx, |line| {
                                    line.set_arrow_size_ratio(value);
                                });
                            });
                        }
                    }),
                )
            })
            .theme(theme.clone())
            .density(density)
    }

    fn with_object_bar_copy_ref_section(
        &self,
        bar: ObjectBar,
        id: ObjectId,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let copy_ref_preview = self.object_reference_for(id).unwrap_or_default();
        bar.section_with(|g| {
            g.item(
                ObjectBarItem::icon_button(
                    SharedString::from(format!("object-bar-copy-ref-{}", id.index())),
                    "at",
                )
                .tooltip("Copy reference")
                .tooltip_description(copy_ref_preview)
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.copy_object_references(&[id], cx);
                    });
                }),
            )
        })
    }

    fn with_object_bar_name_section(
        &self,
        bar: ObjectBar,
        id: ObjectId,
        placeholder: &'static str,
        rename_tooltip: &'static str,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let editing = self.group_layers.rename_target == Some(id);
        let display_name =
            crate::editor::group_layers::layer_display_label(self.session.document(), id);
        let rename_draft = self.group_layers.rename_draft.clone();
        let rename_focus = self.group_layers.rename_focus.clone();
        let copy_ref_preview = self.object_reference_for(id).unwrap_or_default();
        let view_name = view.clone();
        let view_copy = view;
        bar.section_with(|g| {
            g.item(ObjectBarItem::custom_with(move |bar_theme, bar_density| {
                let field_w = match bar_density {
                    Density::Desktop => px(140.0),
                    Density::Touch => px(180.0),
                };
                if editing {
                    TextInput::new(
                        SharedString::from(format!("object-bar-name-input-{}", id.index())),
                        rename_draft,
                    )
                    .placeholder(placeholder)
                    .compact()
                    .width(field_w)
                    .focus_handle(rename_focus)
                    .select_all_on_focus(true)
                    .on_change({
                        let view = view_name.clone();
                        move |next, _, cx| {
                            view.update(cx, |this, cx| {
                                this.group_layers.rename_draft = next;
                                cx.notify();
                            });
                        }
                    })
                    .on_submit({
                        let view = view_name.clone();
                        move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.commit_object_bar_rename(window, cx, true);
                            });
                        }
                    })
                    .on_blur({
                        let view = view_name.clone();
                        move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.commit_object_bar_rename(window, cx, false);
                            });
                        }
                    })
                    .on_escape({
                        let view = view_name.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.cancel_object_bar_rename(window, cx);
                            });
                        }
                    })
                    .theme(bar_theme.clone())
                    .density(bar_density)
                    .into_any_element()
                } else {
                    let sizes = bar_theme.control_sizes(bar_density);
                    let hover_bg = to_hsla(bar_theme.button_hover_bg());
                    let tip_theme = bar_theme.clone();
                    div()
                        .id(SharedString::from(format!("object-bar-name-{}", id.index())))
                        .h(px(sizes.button_sm))
                        .px(px(sizes.inset_x_compact))
                        .min_w(px(44.0))
                        .max_w(field_w)
                        .flex()
                        .flex_row()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(bar_theme.frame.radius(FrameTier::Small)))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            view_name.update(cx, |this, cx| {
                                this.begin_object_bar_name_edit(id, window, cx);
                            });
                        })
                        .tooltip(move |_, cx| {
                            Tooltip::new(rename_tooltip)
                                .description("F2")
                                .theme(tip_theme.clone())
                                .density(bar_density)
                                .into_view(cx)
                        })
                        .child(
                            UiText::new(display_name)
                                .sm()
                                .medium()
                                .color(bar_theme.text.primary)
                                .truncate()
                                .theme(bar_theme.clone()),
                        )
                        .into_any_element()
                }
            }))
            .item(
                ObjectBarItem::icon_button(
                    SharedString::from(format!("object-bar-copy-ref-{}", id.index())),
                    "at",
                )
                .tooltip("Copy reference")
                .tooltip_description(copy_ref_preview)
                .on_click(move |_, cx| {
                    view_copy.update(cx, |this, cx| {
                        this.copy_object_references(&[id], cx);
                    });
                }),
            )
        })
    }

    fn group_bar(
        &self,
        id: ObjectId,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let is_clip = is_clip_group(self.session.document(), id);
        let mut bar = ObjectBar::empty().id("canvas-group-bar");
        if self.session.selection().len() == 1 {
            let placeholder = if is_clip { "Clip Group" } else { "Group" };
            bar = self.with_object_bar_name_section(bar, id, placeholder, "Rename group", cx);
        }
        let mut primary_section = vec![
            ObjectBarItem::icon_button("group-layers", "stack-2")
                .selected(self.group_layers.open)
                .tooltip("Layers")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.toggle_group_layers(Some(id), cx);
                        });
                    }
                }),
            ObjectBarItem::icon_button("group-enter", "layers-intersect")
                .tooltip("Edit group")
                .tooltip_shortcut("Double-click")
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.enter_group_level(id, None, window, cx);
                        });
                    }
                }),
        ];
        if is_clip {
            primary_section.push(
                ObjectBarItem::icon_button("clip-edit-mask", "mask")
                    .tooltip("Edit clipping mask")
                    .tooltip_shortcut("Tab")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_path_edit(None);
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        bar.section(primary_section)
            .section(
                [ObjectBarItem::icon_button("group-ungroup", "layers-linked")
                    .tooltip("Ungroup")
                    .tooltip_shortcut("Ctrl+Shift+G")
                    .on_click({
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.ungroup_selection(cx);
                            });
                        }
                    })],
            )
            .theme(theme.clone())
            .density(density)
    }

    fn path_bar(&self, theme: &Theme, density: Density, cx: &mut Context<Self>) -> ObjectBar {
        let view = cx.entity();
        let editing = self.session.context().mode() == EditorMode::EditPath;
        let editing_clip_mask = editing
            && self.session.selection().active().is_some_and(|id| {
                self.session
                    .document()
                    .object(id)
                    .and_then(|o| o.parent())
                    .is_some_and(|parent| is_clip_group(self.session.document(), parent))
            });

        let mode_btn =
            ObjectBarItem::icon_button("path-mode", if editing { "vector-bezier" } else { "box" })
                .selected(editing)
                .tooltip(if editing_clip_mask {
                    "Done editing mask"
                } else if editing {
                    "Edit Mode"
                } else {
                    "Object Mode"
                })
                .tooltip_shortcut("Tab")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            if this.session.context().mode() == EditorMode::EditPath {
                                this.exit_path_edit();
                            } else {
                                this.enter_path_edit(None);
                            }
                            cx.notify();
                        });
                    }
                });

        let mut bar = ObjectBar::empty().id("canvas-path-bar").section([mode_btn]);

        if editing {
            let select_point = ObjectBarItem::icon_button("path-select-point", "click")
                .selected(
                    self.path_edit.tool == PathEditTool::Select
                        && !self.path_edit.show_transform_handles,
                )
                .tooltip("Select points")
                .tooltip_shortcut("A")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.path_edit.show_transform_handles = false;
                            this.activate_path_select_tool(cx);
                        });
                    }
                });
            let transform_points = ObjectBarItem::icon_button("path-transform-points", "transform-point")
                .selected(
                    self.path_edit.tool == PathEditTool::Select
                        && self.path_edit.show_transform_handles,
                )
                .tooltip("Transform handles")
                .tooltip_shortcut("S")
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.toggle_path_transform_handles(window, cx);
                        });
                    }
                });
            let mut edit_items = vec![
                ObjectBarItem::from(select_point),
                ObjectBarItem::from(transform_points),
                ObjectBarItem::from(self.path_point_tools_item(cx)),
                ObjectBarItem::from(self.path_reshape_tools_item(cx)),
            ];
            if self.path_edit.points.len() >= 2 {
                edit_items.push(ObjectBarItem::from(self.path_align_points_item(cx)));
            }
            bar = bar.section(edit_items);
        }

        let Some(active_id) = self.session.context().selection().active() else {
            return bar.theme(theme.clone()).density(density);
        };
        let Some(Payload::Path(path)) = self.session.document().object_payload(active_id) else {
            return bar.theme(theme.clone()).density(density);
        };

        let can_round = path.has_roundable_corners();
        // Always available in Edit Path so users can open the contour list quickly
        // (single-contour paths still show one row; compound paths list every subpath).
        let show_layers = editing;

        let mut bar = bar
            .section_with(|g| {
                g.item(self.style_presets_item(StylePresetFamily::Shape, cx))
                    .item(self.toolbar_paint(
                        "path-fill",
                        "Fill",
                        TextChrome::PathFill,
                        path.fill.as_ref().unwrap_or(&duckx_core::Paint::Solid(core_rgba(theme.accent))),
                        cx,
                    ))
                    .item(self.toolbar_paint(
                        "path-stroke",
                        "Stroke",
                        TextChrome::PathStroke,
                        &path.stroke,
                        cx,
                    ))
            })
            .section([self.stroke_width_item(
                StrokeDashTarget::Object(active_id),
                StrokeTarget::Path,
                StrokeFields {
                    stroke_width: path.stroke_width,
                    border_dashed: path.border_dashed,
                    border_dash_length: path.border_dash_length,
                    border_dash_gap: path.border_dash_gap,
                    stroke_align: Some(path.stroke_align),
                },
                cx,
            )])
            .section([ObjectBarItem::number(
                "path-corner-radius",
                if can_round { path.corner_radius } else { 0.0 },
                0.0..=512.0,
            )
            .integer()
            .icon("border-radius")
            .tooltip("Border radius")
            .tooltip_description(if can_round {
                "Round sharp corners"
            } else {
                "No sharp corners"
            })
            .disabled(!can_round)
            .on_change({
                let view = view.clone();
                move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.edit_path_style(cx, |path| {
                            path.corner_radius = value.max(0.0);
                        });
                    });
                }
            })]);
        if path.is_compound() {
            let is_nonzero = path.fill_rule() == duckx_core::FillRule::NonZero;
            bar = bar.section([
                ObjectBarItem::icon_button("path-fill-rule", "circle-half")
                    .selected(is_nonzero)
                    .tooltip(if is_nonzero {
                        "Fill rule: NonZero (click for EvenOdd)"
                    } else {
                        "Fill rule: EvenOdd (click for NonZero)"
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_active_path_fill_rule(active_id, cx);
                            });
                        }
                    }),
                ObjectBarItem::icon_button("path-release-compound", "arrows-split")
                    .tooltip("Release compound path")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.release_active_compound(active_id, cx);
                            });
                        }
                    }),
            ]);
        }
        if !editing
            && self
                .uniform_selected_ids(|payload| matches!(payload, Payload::Path(_)))
                .is_some()
        {
            bar = bar.section([self.pathfinder_item(cx)]);
        }
        if !editing && self.session.selection().len() >= 2 {
            bar = bar.section([
                ObjectBarItem::icon_button("path-make-compound", "layers-linked")
                    .tooltip("Make compound path")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.make_compound_selection(cx);
                            });
                        }
                    }),
            ]);
        } else if !editing && self.session.selection().len() == 1 {
            bar = bar.section([self.embed_link_item(active_id, cx)]);
        }
        if show_layers {
            bar = bar.section([ObjectBarItem::icon_button("path-layers", "stack-2")
                .selected(self.path_edit.layer_open)
                .tooltip("Path Layers")
                .on_click({
                    let view = view;
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.path_edit.layer_open = !this.path_edit.layer_open;
                            this.path_edit.point_tools_open = false;
                            this.path_edit.reshape_tools_open = false;
                            this.path_edit.align_open = false;
                            this.path_edit.round_open = false;
                            this.path_edit.pathfinder_more_open = false;
                            cx.notify();
                        });
                    }
                })]);
        }
        bar.theme(theme.clone()).density(density)
    }

    fn edit_stroke_fields(
        &mut self,
        target: StrokeTarget,
        cx: &mut Context<Self>,
        mutate: impl Fn(&mut Rgba, &mut f32, &mut bool, &mut f32, &mut f32),
    ) {
        match target {
            StrokeTarget::Path => self.edit_path_style(cx, |path| {
                let before = path.stroke.representative_rgba();
                let mut stroke = before;
                mutate(
                    &mut stroke,
                    &mut path.stroke_width,
                    &mut path.border_dashed,
                    &mut path.border_dash_length,
                    &mut path.border_dash_gap,
                );
                if stroke != before {
                    path.stroke = duckx_core::Paint::Solid(stroke);
                }
            }),
            StrokeTarget::Text => self.edit_active_text(cx, |text| {
                mutate(
                    &mut text.stroke,
                    &mut text.stroke_width,
                    &mut text.border_dashed,
                    &mut text.border_dash_length,
                    &mut text.border_dash_gap,
                );
            }),
            StrokeTarget::Draw => self.edit_draw_style(cx, |draw| {
                let mut stroke = draw.default_stroke;
                let mut width = draw.default_width;
                let mut dashed = draw.default_dashed;
                let mut dash_len = draw.default_dash_length;
                let mut dash_gap = draw.default_dash_gap;
                mutate(
                    &mut stroke,
                    &mut width,
                    &mut dashed,
                    &mut dash_len,
                    &mut dash_gap,
                );
                if stroke != draw.default_stroke {
                    draw.set_stroke_color(stroke);
                }
                if (width - draw.default_width).abs() > 1e-4 {
                    draw.adjust_stroke_width(width);
                }
                if dashed != draw.default_dashed {
                    draw.set_dashed(dashed);
                }
                if (dash_len - draw.default_dash_length).abs() > 1e-4 {
                    draw.set_dash_length(dash_len);
                }
                if (dash_gap - draw.default_dash_gap).abs() > 1e-4 {
                    draw.set_dash_gap(dash_gap);
                }
            }),
            StrokeTarget::DrawTool => self.edit_draw_tool_recent_style(cx, |d| {
                mutate(
                    &mut d.stroke,
                    &mut d.stroke_width,
                    &mut d.stroke_dashed,
                    &mut d.stroke_dash_length,
                    &mut d.stroke_dash_gap,
                );
                d.stroke_width = d.stroke_width.clamp(0.5, 255.0);
                d.stroke_dash_length = d.stroke_dash_length.clamp(1.0, 255.0);
                d.stroke_dash_gap = d.stroke_dash_gap.clamp(1.0, 255.0);
            }),
            StrokeTarget::Line => self.edit_line_style(cx, |line| {
                mutate(
                    &mut line.stroke,
                    &mut line.stroke_width,
                    &mut line.stroke_dashed,
                    &mut line.stroke_dash_length,
                    &mut line.stroke_dash_gap,
                );
                line.stroke_width = line.stroke_width.clamp(0.0, 255.0);
                line.stroke_dash_length = line.stroke_dash_length.clamp(1.0, 255.0);
                line.stroke_dash_gap = line.stroke_dash_gap.clamp(1.0, 255.0);
            }),
            StrokeTarget::Flow => self.edit_selected_flow(cx, |flow, _| {
                mutate(
                    &mut flow.stroke,
                    &mut flow.stroke_width,
                    &mut flow.stroke_dashed,
                    &mut flow.stroke_dash_length,
                    &mut flow.stroke_dash_gap,
                );
                flow.set_stroke_width(flow.stroke_width);
                flow.stroke_dash_length = flow.stroke_dash_length.clamp(1.0, 256.0);
                flow.stroke_dash_gap = flow.stroke_dash_gap.clamp(1.0, 256.0);
            }),
            StrokeTarget::FlowTool => self.edit_flow_tool_recent_style(cx, |f| {
                mutate(
                    &mut f.stroke,
                    &mut f.stroke_width,
                    &mut f.stroke_dashed,
                    &mut f.stroke_dash_length,
                    &mut f.stroke_dash_gap,
                );
                f.stroke_width = f.stroke_width.clamp(0.0, 64.0);
                f.stroke_dash_length = f.stroke_dash_length.clamp(1.0, 256.0);
                f.stroke_dash_gap = f.stroke_dash_gap.clamp(1.0, 256.0);
            }),
            StrokeTarget::Frame => self.edit_active_frame(cx, |frame| {
                mutate(
                    &mut frame.stroke,
                    &mut frame.stroke_width,
                    &mut frame.border_dashed,
                    &mut frame.border_dash_length,
                    &mut frame.border_dash_gap,
                );
                frame.stroke_width = frame.stroke_width.clamp(0.0, 255.0);
                frame.border_dash_length = frame.border_dash_length.clamp(1.0, 256.0);
                frame.border_dash_gap = frame.border_dash_gap.clamp(1.0, 256.0);
            }),
        }
    }

    /// Closes unrelated chrome before the dash popover opens.
    /// Text stroke lives inside the background popover, so that popover stays up.
    fn dismiss_chrome_around_stroke(&mut self, target: StrokeTarget) {
        self.picker = None;
        self.flow.close_popovers();
        self.styles.presets_open = false;
        self.styles.preset_context_menu = None;
        if matches!(target, StrokeTarget::Text) {
            self.text_bar.close_character_popover();
        } else {
            self.text_bar.close_popovers();
        }
    }

    fn note_text_bar_child_closed(&mut self) {
        if self.text_bar.background_open {
            self.text_bar.child_menu_closed_at = Some(std::time::Instant::now());
        }
    }

    fn stroke_width_item(
        &self,
        dash_target: StrokeDashTarget,
        target: StrokeTarget,
        fields: StrokeFields,
        cx: &mut Context<Self>,
    ) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.stroke_dash_open == Some(dash_target);
        let dashed = fields.border_dashed;
        let dash_length = fields.border_dash_length;
        let dash_gap = fields.border_dash_gap;
        let stroke_align = fields.stroke_align;

        let mut stroke_input = ObjectBarItem::number(
            target.width_id(),
            fields.stroke_width,
            0.0..=target.max_width(),
        )
        .integer()
        .icon("square-dashed")
        .active(open)
        .on_click({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    if this.stroke_dash_open != Some(dash_target)
                        || this.picker.is_some()
                        || this.styles.presets_open
                        || this.text_bar.popover_open
                    {
                        this.dismiss_chrome_around_stroke(target);
                        this.stroke_dash_open = Some(dash_target);
                        cx.notify();
                    }
                });
            }
        })
        .on_icon_click({
            let view = view.clone();
            move |_, cx| {
                view.update(cx, |this, cx| {
                    let opening = this.stroke_dash_open != Some(dash_target);
                    this.stroke_dash_open = opening.then_some(dash_target);
                    if opening {
                        this.dismiss_chrome_around_stroke(target);
                    }
                    cx.notify();
                });
            }
        })
        .on_change({
            let view = view.clone();
            move |value, _, cx| {
                view.update(cx, |this, cx| {
                    this.edit_stroke_fields(target, cx, |stroke, stroke_width, _, _, _| {
                        *stroke_width = value.max(0.0);
                        if *stroke_width > 0.001 && stroke.a <= 0.001 {
                            *stroke = DEFAULT_STROKE;
                        }
                    });
                });
            }
        });

        if !open {
            let description = match stroke_align {
                Some(duckx_core::StrokeAlign::Inner) => "Inner · Click for stroke options",
                Some(duckx_core::StrokeAlign::Center) => "Center · Click for stroke options",
                Some(duckx_core::StrokeAlign::Outer) => "Outer · Click for stroke options",
                None => "Click for dash line",
            };
            stroke_input = stroke_input
                .tooltip("Stroke width")
                .tooltip_description(description);
        }

        ObjectBarItem::popover_for(target.popover_id(), stroke_input)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(if stroke_align.is_some() {
                Frame::medium().col()
            } else {
                Frame::medium().row().align_center()
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.stroke_dash_open.take().is_some() {
                            this.note_text_bar_child_closed();
                            cx.notify();
                        }
                    });
                }
            })
            .content(move |theme, density| {
                let dash_toggle = Button::icon_square("line-dashed")
                    .id(target.dash_id())
                    .small()
                    .selected(dashed)
                    .tooltip("Dashline")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_stroke_fields(
                                    target,
                                    cx,
                                    |stroke, stroke_width, border_dashed, _, _| {
                                        *border_dashed = !*border_dashed;
                                        if *border_dashed {
                                            reveal_stroke(stroke, stroke_width);
                                        }
                                    },
                                );
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                let dash_number = |id: &'static str,
                                   label: &'static str,
                                   tip: &'static str,
                                   value: f32,
                                   is_gap: bool| {
                    let view = view.clone();
                    Frame::small()
                        .transparent()
                        .row()
                        .align_center()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            UiText::new(label)
                                .xs()
                                .secondary()
                                .nowrap()
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(
                            NumberInput::new(id, value, 1.0..=256.0)
                                .integer()
                                .compact()
                                .show_steppers(false)
                                .show_label(false)
                                .tooltip(tip)
                                .width(NumberInput::compact_digits_width(3, theme, density))
                                .on_change(move |val, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.edit_stroke_fields(
                                            target,
                                            cx,
                                            |stroke,
                                             stroke_width,
                                             border_dashed,
                                             dash_len,
                                             dash_gap| {
                                                if is_gap {
                                                    *dash_gap = val.max(0.5);
                                                } else {
                                                    *dash_len = val.max(0.5);
                                                }
                                                if !*border_dashed {
                                                    *border_dashed = true;
                                                    reveal_stroke(stroke, stroke_width);
                                                }
                                            },
                                        );
                                    });
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                };

                let dash_row = Row::new()
                    .gap_medium()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(dash_toggle)
                    .child(
                        Divider::vertical()
                            .length(px(density.sizes().chip))
                            .theme(theme.clone()),
                    )
                    .child(dash_number(
                        target.dash_length_id(),
                        "Dash",
                        "Dash length",
                        dash_length,
                        false,
                    ))
                    .child(dash_number(
                        target.dash_gap_id(),
                        "Gap",
                        "Dash gap",
                        dash_gap,
                        true,
                    ));

                if let Some(current_align) = stroke_align {
                    let align_btn =
                        |id: &'static str,
                         label: &'static str,
                         tip: &'static str,
                         next: duckx_core::StrokeAlign| {
                            let view = view.clone();
                            Button::new(label)
                                .id(id)
                                .small()
                                .selected(current_align == next)
                                .tooltip(tip)
                                .on_click(move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.edit_path_style(cx, |path| {
                                            path.stroke_align = next;
                                            let mut stroke = path.stroke.representative_rgba();
                                            let before = stroke;
                                            reveal_stroke(&mut stroke, &mut path.stroke_width);
                                            if !path.stroke.is_visible() && stroke != before {
                                                path.stroke = duckx_core::Paint::Solid(stroke);
                                            }
                                        });
                                    });
                                })
                                .theme(theme.clone())
                                .density(density)
                        };
                    let align_row = Row::new()
                        .gap_small()
                        .align_center(true)
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            UiText::new("Align")
                                .xs()
                                .secondary()
                                .nowrap()
                                .theme(theme.clone())
                                .density(density),
                        )
                        .child(align_btn(
                            "path-stroke-align-inner",
                            "Inner",
                            "Align stroke inside path",
                            duckx_core::StrokeAlign::Inner,
                        ))
                        .child(align_btn(
                            "path-stroke-align-center",
                            "Center",
                            "Center stroke on path",
                            duckx_core::StrokeAlign::Center,
                        ))
                        .child(align_btn(
                            "path-stroke-align-outer",
                            "Outer",
                            "Align stroke outside path",
                            duckx_core::StrokeAlign::Outer,
                        ));

                    gpui_duckx::Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(align_row)
                        .child(Divider::horizontal().theme(theme.clone()))
                        .child(dash_row)
                        .into_any_element()
                } else {
                    dash_row.into_any_element()
                }
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn split_tool_trigger(
        &self,
        main_id: &'static str,
        arrow_id: &'static str,
        icon: &'static str,
        tip: &'static str,
        tip_desc: &'static str,
        active: bool,
        open: bool,
        on_main_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
        on_arrow_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
    ) -> ObjectBarItem {
        let on_main_click = std::sync::Arc::new(on_main_click);
        let on_arrow_click = std::sync::Arc::new(on_arrow_click);
        let on_right_click = on_arrow_click.clone();
        ObjectBarItem::custom_with(move |theme, density| {
            let chevron_w = (density.sizes().button_sm * 0.6).round().max(14.0);
            let on_main = on_main_click.clone();
            let on_arrow = on_arrow_click.clone();
            let on_right = on_right_click.clone();

            let mut main_btn = Button::icon_square(icon)
                .id(main_id)
                .small()
                .selected(active)
                .on_click(move |w, cx| on_main(w, cx))
                .theme(theme.clone())
                .density(density);
            if !open {
                main_btn = main_btn.tooltip(tip).tooltip_description(tip_desc);
            }
            let main_wrap = div()
                .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                    cx.stop_propagation();
                    on_right(w, cx);
                })
                .child(main_btn);

            let mut arrow_btn = Button::icon_square("chevron-down")
                .id(arrow_id)
                .small()
                .ghost()
                .width(px(chevron_w))
                .padding(px(2.0))
                .selected(open)
                .on_click(move |w, cx| on_arrow(w, cx))
                .theme(theme.clone())
                .density(density);
            if !open {
                arrow_btn = arrow_btn.tooltip("More tools");
            }

            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(1.0))
                .child(main_wrap)
                .child(arrow_btn)
                .into_any_element()
        })
        .into()
    }

    fn path_point_tools_item(&self, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.path_edit.point_tools_open;
        let tool = self.path_edit.tool;
        let last = self.path_edit.last_point_tool;
        let active = tool == last.to_edit_tool();

        let toggle_popup = {
            let view = view.clone();
            move |cx: &mut gpui::App| {
                view.update(cx, |this, cx| {
                    let opening = !this.path_edit.point_tools_open;
                    this.close_transient_popovers();
                    this.path_edit.point_tools_open = opening;
                    cx.notify();
                });
            }
        };

        let trigger = self.split_tool_trigger(
            "path-point-tools-btn",
            "path-point-tools-arrow",
            last.icon(),
            last.label(),
            "Click to use · Arrow for more",
            active,
            open,
            {
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let last = this.path_edit.last_point_tool;
                        if last == PathPointTool::MergePoint
                            && this.can_merge_selected_path_points()
                        {
                            this.close_transient_popovers();
                            this.merge_selected_path_points(cx);
                            return;
                        }
                        if this.path_edit.tool != last.to_edit_tool() {
                            this.close_transient_popovers();
                            this.path_edit.tool = last.to_edit_tool();
                            this.path_edit.pen = None;
                            this.path_edit.round = None;
                            this.path_edit.hover_insert = None;
                            this.path_edit.hover_continue_cursor = None;
                            this.end_snap();
                            cx.notify();
                        } else {
                            let opening = !this.path_edit.point_tools_open;
                            this.close_transient_popovers();
                            this.path_edit.point_tools_open = opening;
                            cx.notify();
                        }
                    });
                }
            },
            move |_, cx| toggle_popup(cx),
        );

        ObjectBarItem::popover_for("path-point-tools", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().row().align_center())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.path_edit.point_tools_open {
                            this.path_edit.point_tools_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content({
                let view = view.clone();
                move |theme, density| {
                    let tool_btn = |id: &'static str,
                                    icon: &'static str,
                                    tip: &'static str,
                                    desc: Option<&'static str>,
                                    shortcut: Option<&'static str>,
                                    kind: PathPointTool| {
                        let selected = tool == kind.to_edit_tool();
                        let view = view.clone();
                        let mut btn = Button::icon_square(icon)
                            .id(id)
                            .small()
                            .selected(selected)
                            .tooltip(tip)
                            .on_click(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.path_edit.last_point_tool = kind;
                                    this.path_edit.point_tools_open = false;
                                    if kind == PathPointTool::MergePoint
                                        && this.can_merge_selected_path_points()
                                    {
                                        this.path_edit.tool = PathEditTool::Select;
                                        this.path_edit.pen = None;
                                        this.path_edit.round = None;
                                        this.path_edit.hover_insert = None;
                                        this.path_edit.hover_continue_cursor = None;
                                        this.end_snap();
                                        this.merge_selected_path_points(cx);
                                        return;
                                    }
                                    let target = kind.to_edit_tool();
                                    let next = if this.path_edit.tool == target {
                                        PathEditTool::Select
                                    } else {
                                        target
                                    };
                                    this.path_edit.tool = next;
                                    this.path_edit.pen = None;
                                    this.path_edit.round = None;
                                    this.path_edit.round_open = false;
                                    this.path_edit.hover_insert = None;
                                    this.path_edit.hover_continue_cursor = None;
                                    this.end_snap();
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density);
                        if let Some(desc) = desc {
                            btn = btn.tooltip_description(desc);
                        }
                        if let Some(sc) = shortcut {
                            btn = btn.tooltip_shortcut(sc);
                        }
                        btn
                    };
                    Row::new()
                        .gap_small()
                        .align_center(true)
                        .theme(theme.clone())
                        .density(density)
                        .child(tool_btn(
                            "path-add-point",
                            "pointer-plus",
                            "Add point",
                            Some("Insert on edge or continue open end"),
                            None,
                            PathPointTool::AddPoint,
                        ))
                        .child(tool_btn(
                            "path-delete-point",
                            "pointer-minus",
                            "Delete point",
                            None,
                            None,
                            PathPointTool::DeletePoint,
                        ))
                        .child(tool_btn(
                            "path-merge-points",
                            "arrows-join-2",
                            "Merge points",
                            Some("Merge adjacent points or open ends"),
                            Some("Ctrl+J"),
                            PathPointTool::MergePoint,
                        ))
                        .into_any_element()
                }
            })
    }

    fn path_reshape_tools_item(&self, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let tool = self.path_edit.tool;
        let round_active = tool == PathEditTool::RoundCorner;
        let show_radius = self.path_edit.round_open && self.path_edit.round.is_some();
        let open = self.path_edit.reshape_tools_open || show_radius;
        let radius = self.path_edit.round_radius;
        let last = self.path_edit.last_reshape_tool;
        let active = tool == last.to_edit_tool();

        let toggle_popup = {
            let view = view.clone();
            move |cx: &mut gpui::App| {
                view.update(cx, |this, cx| {
                    let opening = !(this.path_edit.reshape_tools_open
                        || (this.path_edit.round_open && this.path_edit.round.is_some()));
                    this.close_transient_popovers();
                    this.path_edit.reshape_tools_open = opening;
                    this.path_edit.round_open = opening && this.path_edit.round.is_some();
                    cx.notify();
                });
            }
        };

        let trigger = self.split_tool_trigger(
            "path-reshape-tools-btn",
            "path-reshape-tools-arrow",
            last.icon(),
            last.label(),
            "Click to use · Arrow for more",
            active,
            open,
            {
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let last = this.path_edit.last_reshape_tool;
                        match last {
                            PathReshapeTool::RoundCorner => {
                                if this.path_edit.tool != PathEditTool::RoundCorner {
                                    this.close_transient_popovers();
                                    this.path_edit.tool = PathEditTool::RoundCorner;
                                    this.path_edit.pen = None;
                                    this.path_edit.hover_insert = None;
                                    this.path_edit.hover_continue_cursor = None;
                                    this.end_snap();
                                    cx.notify();
                                } else {
                                    let opening = !(this.path_edit.reshape_tools_open
                                        || (this.path_edit.round_open
                                            && this.path_edit.round.is_some()));
                                    this.close_transient_popovers();
                                    this.path_edit.reshape_tools_open = opening;
                                    this.path_edit.round_open =
                                        opening && this.path_edit.round.is_some();
                                    cx.notify();
                                }
                            }
                            PathReshapeTool::Corner | PathReshapeTool::Curve => {
                                let target = last.to_edit_tool();
                                if this.path_edit.tool != target {
                                    this.close_transient_popovers();
                                    this.path_edit.pen = None;
                                    this.path_edit.round = None;
                                    this.path_edit.round_open = false;
                                    this.path_edit.hover_insert = None;
                                    this.path_edit.hover_continue_cursor = None;
                                    this.end_snap();
                                    if !this.path_edit.points.is_empty() {
                                        this.reshape_points(cx, last == PathReshapeTool::Curve);
                                    } else {
                                        this.path_edit.tool = target;
                                        cx.notify();
                                    }
                                } else {
                                    let opening = !this.path_edit.reshape_tools_open;
                                    this.close_transient_popovers();
                                    this.path_edit.reshape_tools_open = opening;
                                    cx.notify();
                                }
                            }
                        }
                    });
                }
            },
            move |_, cx| toggle_popup(cx),
        );

        ObjectBarItem::popover_for("path-reshape-tools", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().row().align_center())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.path_edit.reshape_tools_open || this.path_edit.round_open {
                            this.path_edit.reshape_tools_open = false;
                            this.path_edit.round_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content({
                let view = view.clone();
                move |theme, density| {
                    let action_btn = |id: &'static str, kind: PathReshapeTool| {
                        let view = view.clone();
                        let selected = tool == kind.to_edit_tool();
                        Button::icon_square(kind.icon())
                            .id(id)
                            .small()
                            .selected(selected)
                            .tooltip(kind.label())
                            .on_click(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.path_edit.last_reshape_tool = kind;
                                    this.path_edit.reshape_tools_open = false;
                                    this.path_edit.round_open = false;
                                    this.path_edit.pen = None;
                                    this.path_edit.round = None;
                                    this.path_edit.hover_insert = None;
                                    this.path_edit.hover_continue_cursor = None;
                                    this.end_snap();
                                    let target = kind.to_edit_tool();
                                    if !this.path_edit.points.is_empty()
                                        && this.path_edit.tool != target
                                    {
                                        this.reshape_points(cx, kind == PathReshapeTool::Curve);
                                    } else {
                                        this.path_edit.tool = if this.path_edit.tool == target {
                                            PathEditTool::Select
                                        } else {
                                            target
                                        };
                                        cx.notify();
                                    }
                                });
                            })
                            .theme(theme.clone())
                            .density(density)
                    };
                    let round_btn = Button::icon_square("border-corner-rounded")
                        .id("path-round")
                        .small()
                        .selected(round_active)
                        .tooltip("Round corner")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.path_edit.last_reshape_tool = PathReshapeTool::RoundCorner;
                                    let next = if this.path_edit.tool == PathEditTool::RoundCorner {
                                        PathEditTool::Select
                                    } else {
                                        PathEditTool::RoundCorner
                                    };
                                    this.path_edit.tool = next;
                                    this.path_edit.pen = None;
                                    this.path_edit.reshape_tools_open = false;
                                    this.path_edit.hover_insert = None;
                                    this.path_edit.hover_continue_cursor = None;
                                    this.end_snap();
                                    if next != PathEditTool::RoundCorner {
                                        this.path_edit.round = None;
                                        this.path_edit.round_open = false;
                                    }
                                    cx.notify();
                                });
                            }
                        })
                        .theme(theme.clone())
                        .density(density);

                    let mut row = Row::new()
                        .gap_small()
                        .align_center(true)
                        .theme(theme.clone())
                        .density(density)
                        .child(action_btn("path-corner", PathReshapeTool::Corner))
                        .child(action_btn("path-curve", PathReshapeTool::Curve))
                        .child(round_btn);

                    if show_radius {
                        row = row
                            .child(
                                Divider::vertical()
                                    .length(px(density.sizes().chip))
                                    .theme(theme.clone()),
                            )
                            .child(
                                Frame::small()
                                    .transparent()
                                    .row()
                                    .align_center()
                                    .theme(theme.clone())
                                    .density(density)
                                    .child(
                                        UiText::new("Radius")
                                            .xs()
                                            .secondary()
                                            .nowrap()
                                            .theme(theme.clone())
                                            .density(density),
                                    )
                                    .child(
                                        NumberInput::new("path-round-radius", radius, 0.0..=512.0)
                                            .integer()
                                            .compact()
                                            .show_steppers(false)
                                            .show_label(false)
                                            .width(NumberInput::compact_digits_width(
                                                3, theme, density,
                                            ))
                                            .tooltip("Corner radius")
                                            .on_change({
                                                let view = view.clone();
                                                move |value, _, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.path_edit.round_radius =
                                                            value.max(0.0);
                                                        if let Some(base) =
                                                            this.path_edit.round.clone()
                                                        {
                                                            this.apply_round(
                                                                base.id,
                                                                base.indexes,
                                                                cx,
                                                            );
                                                        }
                                                    });
                                                }
                                            })
                                            .theme(theme.clone())
                                            .density(density),
                                    ),
                            );
                    }
                    row.into_any_element()
                }
            })
    }

    fn path_align_points_item(&self, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.path_edit.align_open;
        let count = self.path_edit.points.len();
        let can_distribute = count >= 3;
        let key_point = self
            .path_edit
            .key_point
            .filter(|kp| self.path_edit.points.contains(kp));

        let mut trigger =
            ObjectBarItem::icon_button("path-align-points-btn", "layout-align-center")
                .selected(open || key_point.is_some())
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            let opening = !this.path_edit.align_open;
                            this.close_transient_popovers();
                            this.path_edit.align_open = opening;
                            cx.notify();
                        });
                    }
                });
        if !open {
            trigger = trigger
                .tooltip("Align points")
                .tooltip_description(if key_point.is_some() {
                    "Align to Key Point"
                } else {
                    "Click a selected point again for key"
                });
        }

        ObjectBarItem::popover_for("path-align-points", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().col())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.path_edit.align_open {
                            this.path_edit.align_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content(move |theme, density| {
                let header = if let Some(kp) = key_point {
                    let label = format!("Key: Point {}", kp.index + 1);
                    Row::new()
                        .gap_small()
                        .justify_between()
                        .fill()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .density(density)
                                .child(Icon::new("key").size(px(12.0)).theme(theme.clone()))
                                .child(UiText::new(label).xs().primary().theme(theme.clone())),
                        )
                        .child(
                            Button::icon_square("x")
                                .id("bar-align-pts-clear-key")
                                .small()
                                .tooltip("Clear Key Point")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            if this.path_edit.key_point.take().is_some() {
                                                cx.notify();
                                            }
                                        });
                                    }
                                })
                                .theme(theme.clone())
                                .density(density),
                        )
                        .into_any_element()
                } else {
                    UiText::new(format!("{count} points · click point for key"))
                        .xs()
                        .muted()
                        .theme(theme.clone())
                        .into_any_element()
                };

                let align_btn =
                    |id: &'static str, icon: &'static str, tip: &'static str, kind: AlignKind| {
                        let view = view.clone();
                        Button::icon_square(icon)
                            .id(id)
                            .small()
                            .tooltip(tip)
                            .on_click(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.align_selected_path_points(kind, cx);
                                });
                            })
                            .theme(theme.clone())
                            .density(density)
                    };
                let dist_btn = |id: &'static str,
                                icon: &'static str,
                                tip: &'static str,
                                kind: DistributeKind| {
                    let view = view.clone();
                    Button::icon_square(icon)
                        .id(id)
                        .small()
                        .disabled(!can_distribute)
                        .tooltip(tip)
                        .on_click(move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.distribute_selected_path_points(kind, cx);
                            });
                        })
                        .theme(theme.clone())
                        .density(density)
                };

                let div_h = px(density.sizes().chip);
                let btn_row = Row::new()
                    .gap_small()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(align_btn(
                        "bar-align-pts-left",
                        "layout-align-left",
                        "Align Left",
                        AlignKind::Left,
                    ))
                    .child(align_btn(
                        "bar-align-pts-center-h",
                        "layout-align-center",
                        "Align Horizontal Centers",
                        AlignKind::CenterH,
                    ))
                    .child(align_btn(
                        "bar-align-pts-right",
                        "layout-align-right",
                        "Align Right",
                        AlignKind::Right,
                    ))
                    .child(Divider::vertical().length(div_h).theme(theme.clone()))
                    .child(align_btn(
                        "bar-align-pts-top",
                        "layout-align-top",
                        "Align Top",
                        AlignKind::Top,
                    ))
                    .child(align_btn(
                        "bar-align-pts-center-v",
                        "layout-align-middle",
                        "Align Vertical Centers",
                        AlignKind::CenterV,
                    ))
                    .child(align_btn(
                        "bar-align-pts-bottom",
                        "layout-align-bottom",
                        "Align Bottom",
                        AlignKind::Bottom,
                    ))
                    .child(Divider::vertical().length(div_h).theme(theme.clone()))
                    .child(dist_btn(
                        "bar-dist-pts-h",
                        "layout-distribute-horizontal",
                        "Distribute Horizontal Spacing",
                        DistributeKind::Horizontal,
                    ))
                    .child(dist_btn(
                        "bar-dist-pts-v",
                        "layout-distribute-vertical",
                        "Distribute Vertical Spacing",
                        DistributeKind::Vertical,
                    ));

                Column::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(header)
                    .child(btn_row)
                    .into_any_element()
            })
    }

    fn text_bar(
        &self,
        active_id: ObjectId,
        text: &Text,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let selected = self.active_text_selection(active_id, cx);
        let bold = selected.as_ref().map_or(text.weight >= 650.0, |range| {
            text.range_is_bold(range.clone())
        });
        let italic = selected
            .as_ref()
            .map_or(text.italic, |range| text.range_is_italic(range.clone()));
        let strikethrough = selected.as_ref().map_or(text.strikethrough, |range| {
            text.range_is_strikethrough(range.clone())
        });
        let ink = selected
            .as_ref()
            .map_or(text.color, |range| text.range_color(range.clone()));
        ObjectBar::empty()
            .id("canvas-text-bar")
            .section([self.style_presets_item(StylePresetFamily::Text, cx)])
            .section_with(|g| {
                g.item(
                    ObjectBarItem::icon_button("text-bold", "bold")
                        .selected(bold)
                        .tooltip("Bold")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let range = this.active_text_selection(active_id, cx);
                                    this.edit_active_text(cx, |text| {
                                        if let Some(range) = range.clone() {
                                            let next = if text.range_is_bold(range.clone()) {
                                                500.0
                                            } else {
                                                700.0
                                            };
                                            text.set_range_weight(range, next);
                                        } else {
                                            let next =
                                                if text.weight >= 650.0 { 500.0 } else { 700.0 };
                                            text.set_all_weight(next);
                                        }
                                    });
                                });
                            }
                        }),
                )
                .item(
                    ObjectBarItem::icon_button("text-italic", "italic")
                        .selected(italic)
                        .tooltip("Italic")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let range = this.active_text_selection(active_id, cx);
                                    this.edit_active_text(cx, |text| {
                                        if let Some(range) = range.clone() {
                                            let next = !text.range_is_italic(range.clone());
                                            text.set_range_italic(range, next);
                                        } else {
                                            text.set_all_italic(!text.italic);
                                        }
                                    });
                                });
                            }
                        }),
                )
                .item(
                    ObjectBarItem::icon_button("text-strike", "strikethrough")
                        .selected(strikethrough)
                        .tooltip("Strikethrough")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let range = this.active_text_selection(active_id, cx);
                                    this.edit_active_text(cx, |text| {
                                        if let Some(range) = range.clone() {
                                            let next = !text.range_is_strikethrough(range.clone());
                                            text.set_range_strikethrough(range, next);
                                        } else {
                                            text.set_all_strikethrough(!text.strikethrough);
                                        }
                                    });
                                });
                            }
                        }),
                )
                .item(self.text_character_paragraph_item(text, cx))
            })
            .section([
                ObjectBarItem::number("text-size", text.font_size, 6.0..=512.0)
                    .integer()
                    .icon("text-size")
                    .tooltip("Font size")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| text.set_font_size(value));
                            });
                        }
                    }),
                ObjectBarItem::number("text-padding", text.padding, 0.0..=128.0)
                    .integer()
                    .icon("box-padding")
                    .tooltip("Padding")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_text(cx, |text| {
                                    text.padding = value.max(0.0);
                                    text.ensure_height_for_content();
                                });
                            });
                        }
                    }),
            ])
            .section([self.toolbar_color("text-ink", "Ink", TextChrome::Ink, ink, cx)])
            .section([self.text_background_item(active_id, text, cx)])
            .section([self.text_create_outline_item(cx)])
            .section_with(|g| {
                g.item(self.text_translate_item(active_id, cx))
                    .when(self.session.selection().len() == 1, |g| {
                        g.item(self.embed_link_item(active_id, cx))
                    })
            })
            .theme(theme.clone())
            .density(density)
    }

    /// Fill, stroke, dash, and corner radius, tucked behind one trigger.
    fn text_background_item(
        &self,
        active_id: ObjectId,
        text: &Text,
        cx: &mut Context<Self>,
    ) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.text_bar.background_open;
        let child_overlay = self.picker.is_some() || self.stroke_dash_open.is_some();

        let mut trigger = ObjectBarItem::icon_button("text-background-btn", "background")
            .selected(open)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let opening = !this.text_bar.background_open;
                        this.text_bar.background_open = opening;
                        this.picker = None;
                        this.stroke_dash_open = None;
                        if opening {
                            this.text_bar.close_character_popover();
                            this.styles.presets_open = false;
                            this.styles.preset_context_menu = None;
                            this.comic.layout_popover_open = false;
                        }
                        cx.notify();
                    });
                }
            });
        if !open {
            trigger = trigger
                .tooltip("Background")
                .tooltip_description("Fill, stroke, and corner radius");
        }

        let mut popover = ObjectBarItem::popover_for("text-background", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().row().align_center())
            .consume_outside_press(!child_overlay)
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.picker.is_some()
                            || this.stroke_dash_open.is_some()
                            || this.text_bar.child_menu_closed_at.is_some_and(|closed| {
                                closed.elapsed() < std::time::Duration::from_millis(80)
                            })
                        {
                            return;
                        }
                        if this.text_bar.background_open {
                            this.text_bar.background_open = false;
                            cx.notify();
                        }
                    });
                }
            });

        if open {
            let fill = self.toolbar_color("text-fill", "Fill", TextChrome::Fill, text.fill, cx);
            let stroke =
                self.toolbar_color("text-stroke", "Stroke", TextChrome::Stroke, text.stroke, cx);
            let stroke_width = self.stroke_width_item(
                StrokeDashTarget::Object(active_id),
                StrokeTarget::Text,
                StrokeFields {
                    stroke_width: text.stroke_width,
                    border_dashed: text.border_dashed,
                    border_dash_length: text.border_dash_length,
                    border_dash_gap: text.border_dash_gap,
                    stroke_align: None,
                },
                cx,
            );
            let radius = ObjectBarItem::number("text-radius", text.corner_radius, 0.0..=512.0)
                .integer()
                .icon("border-radius")
                .tooltip("Corner radius")
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_text(cx, |text| {
                                text.corner_radius = value.max(0.0);
                            });
                        });
                    }
                });
            popover = popover.content(move |theme, density| {
                Row::new()
                    .gap_medium()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(ObjectBarItem::from(fill).into_any_element(theme, density))
                    .child(ObjectBarItem::from(stroke).into_any_element(theme, density))
                    .child(ObjectBarItem::from(stroke_width).into_any_element(theme, density))
                    .child(ObjectBarItem::from(radius).into_any_element(theme, density))
                    .into_any_element()
            });
        }

        popover
    }

    /// Character & Paragraph popover: font family combobox with favorites, weight,
    /// alignment (L/C/R), and line height.
    fn text_character_paragraph_item(
        &self,
        text: &Text,
        cx: &mut Context<Self>,
    ) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.text_bar.popover_open;
        let align = text.align;
        let line_height = text.line_height;
        let active_weight = text.weight;
        let active_family: String = text
            .font_family
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(UI_FONT_FAMILY)
            .to_string();

        let (catalog, favorites) = if open {
            (
                self.text_bar.font_catalog.clone(),
                self.text_bar.font_favorites.clone(),
            )
        } else {
            (Vec::new(), Vec::new())
        };

        let mut trigger = ObjectBarItem::icon_button("text-paragraph-btn", "typography")
            .selected(open)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let opening = !this.text_bar.popover_open;
                        this.text_bar.popover_open = opening;
                        if opening {
                            this.picker = None;
                            this.stroke_dash_open = None;
                            this.text_bar.background_open = false;
                            this.text_bar.child_menu_closed_at = None;
                            this.styles.presets_open = false;
                            this.styles.preset_context_menu = None;
                        } else {
                            this.text_bar.close_popovers();
                        }
                        cx.notify();
                    });
                }
            });
        if !open {
            let align_label = match align {
                TextAlign::Left => "Align left",
                TextAlign::Center => "Align center",
                TextAlign::Right => "Align right",
                TextAlign::Justify => "Justify",
            };
            trigger = trigger
                .tooltip("Character & Paragraph")
                .tooltip_description(format!("{active_family} · {align_label}"));
        }

        ObjectBarItem::popover_for("text-paragraph", trigger)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium().col())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.text_bar.font_combobox_open
                            || this.text_bar.weight_dropdown_open
                            || this
                                .text_bar
                                .child_menu_closed_at
                                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(80))
                        {
                            return;
                        }
                        if this.text_bar.popover_open {
                            this.text_bar.close_popovers();
                            cx.notify();
                        }
                    });
                }
            })
            .content({
                let view = view.clone();
                move |theme, density| {
                    let mut items: Vec<DropdownItem> = Vec::new();
                    let fav_entries: Vec<&FontFamilyInfo> = catalog
                        .iter()
                        .filter(|f| is_font_favorite(&favorites, &f.name))
                        .collect();
                    if !fav_entries.is_empty() {
                        items.push(DropdownItem::Group("Favorites".into()));
                        for fam in &fav_entries {
                            items.push(DropdownItem::Option(
                                DropdownOption::new(fam.name.clone(), fam.name.clone())
                                    .favorite(true)
                                    .preview_font(fam.name.clone()),
                            ));
                        }
                        items.push(DropdownItem::Separator);
                    }
                    items.push(DropdownItem::Group("All Fonts".into()));
                    if catalog.is_empty() {
                        let is_fav = is_font_favorite(&favorites, UI_FONT_FAMILY);
                        items.push(DropdownItem::Option(
                            DropdownOption::new(UI_FONT_FAMILY, UI_FONT_FAMILY)
                                .favorite(is_fav)
                                .preview_font(UI_FONT_FAMILY),
                        ));
                    } else {
                        if !catalog
                            .iter()
                            .any(|f| f.name.eq_ignore_ascii_case(&active_family))
                        {
                            let is_fav = is_font_favorite(&favorites, &active_family);
                            items.push(DropdownItem::Option(
                                DropdownOption::new(active_family.clone(), active_family.clone())
                                    .favorite(is_fav)
                                    .preview_font(active_family.clone()),
                            ));
                        }
                        for fam in &catalog {
                            let is_fav = is_font_favorite(&favorites, &fam.name);
                            items.push(DropdownItem::Option(
                                DropdownOption::new(fam.name.clone(), fam.name.clone())
                                    .favorite(is_fav)
                                    .preview_font(fam.name.clone()),
                            ));
                        }
                    }

                    let family_weights: Vec<u16> = catalog
                        .iter()
                        .find(|f| f.name.eq_ignore_ascii_case(&active_family))
                        .map(|f| f.weights.clone())
                        .filter(|w| !w.is_empty())
                        .unwrap_or_else(|| vec![400, 500, 600, 700]);
                    let current_weight = nearest_weight(&family_weights, active_weight);
                    let weight_options: Vec<DropdownOption> = family_weights
                        .iter()
                        .map(|&w| DropdownOption::new(w.to_string(), weight_label(w)))
                        .collect();

                    let menu_w = match density {
                        Density::Desktop => px(264.0),
                        Density::Touch => px(304.0),
                    };

                    let font_combo = Combobox::from_items(
                        "text-font-family",
                        items,
                        Some(SharedString::from(active_family.clone())),
                    )
                    .compact()
                    .width(menu_w)
                    .max_menu_height(px(260.0))
                    .placeholder("Search fonts…")
                    .empty_text("No matching font")
                    .on_open_change({
                        let view = view.clone();
                        move |is_open, _, cx| {
                            view.update(cx, |this, cx| {
                                this.text_bar.font_combobox_open = is_open;
                                if !is_open {
                                    this.text_bar.child_menu_closed_at =
                                        Some(std::time::Instant::now());
                                }
                                cx.notify();
                            });
                        }
                    })
                    .on_toggle_favorite({
                        let view = view.clone();
                        move |fam, _, cx| {
                            let fam = fam.to_string();
                            view.update(cx, |this, cx| {
                                toggle_font_favorite(&mut this.text_bar.font_favorites, &fam);
                                save_font_favorites(&this.text_bar.font_favorites);
                                cx.notify();
                            });
                        }
                    })
                    .on_select({
                        let view = view.clone();
                        move |chosen, _, cx| {
                            let chosen_str = chosen.to_string();
                            view.update(cx, |this, cx| {
                                let clamped_weight = this
                                    .text_bar
                                    .font_catalog
                                    .iter()
                                    .find(|f| f.name.eq_ignore_ascii_case(&chosen_str))
                                    .map(|f| f.weights.as_slice())
                                    .filter(|w| !w.is_empty())
                                    .map(|w| nearest_weight(w, active_weight));
                                this.edit_active_text(cx, |text| {
                                    text.font_family = if chosen_str == UI_FONT_FAMILY {
                                        None
                                    } else {
                                        Some(Arc::from(chosen_str.as_str()))
                                    };
                                    if let Some(w) = clamped_weight {
                                        text.weight = f32::from(w);
                                    }
                                });
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                    let weight_dropdown = Dropdown::new(
                        "text-font-weight",
                        weight_options,
                        Some(SharedString::from(current_weight.to_string())),
                    )
                    .compact()
                    .width(match density {
                        Density::Desktop => px(132.0),
                        Density::Touch => px(152.0),
                    })
                    .on_open_change({
                        let view = view.clone();
                        move |is_open, _, cx| {
                            view.update(cx, |this, cx| {
                                this.text_bar.weight_dropdown_open = is_open;
                                if !is_open {
                                    this.text_bar.child_menu_closed_at =
                                        Some(std::time::Instant::now());
                                }
                                cx.notify();
                            });
                        }
                    })
                    .on_select({
                        let view = view.clone();
                        move |val, _, cx| {
                            if let Ok(w) = val.parse::<u16>() {
                                view.update(cx, |this, cx| {
                                    this.edit_active_text(cx, |text| {
                                        text.weight = f32::from(w);
                                    });
                                });
                            }
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                    let align_btn = |id: &'static str,
                                     icon: &'static str,
                                     tip: &'static str,
                                     next: TextAlign| {
                        let selected = align == next;
                        let view = view.clone();
                        Button::icon_square(icon)
                            .id(id)
                            .small()
                            .selected(selected)
                            .tooltip(tip)
                            .on_click(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.edit_active_text(cx, |text| {
                                        text.align = next;
                                    });
                                    cx.notify();
                                });
                            })
                            .theme(theme.clone())
                            .density(density)
                    };

                    Column::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            UiText::new("Character")
                                .xs()
                                .semibold()
                                .muted()
                                .theme(theme.clone()),
                        )
                        .child(font_combo)
                        .child(weight_dropdown)
                        .child(Divider::horizontal().theme(theme.clone()))
                        .child(
                            UiText::new("Paragraph")
                                .xs()
                                .semibold()
                                .muted()
                                .theme(theme.clone()),
                        )
                        .child(
                            Row::new()
                                .gap_small()
                                .align_center(true)
                                .theme(theme.clone())
                                .density(density)
                                .child(align_btn(
                                    "text-align-left",
                                    "align-left",
                                    "Align left",
                                    TextAlign::Left,
                                ))
                                .child(align_btn(
                                    "text-align-center",
                                    "align-center",
                                    "Align center",
                                    TextAlign::Center,
                                ))
                                .child(align_btn(
                                    "text-align-right",
                                    "align-right",
                                    "Align right",
                                    TextAlign::Right,
                                ))
                                .child(
                                    Divider::vertical()
                                        .length(px(density.sizes().chip))
                                        .theme(theme.clone()),
                                )
                                .child(
                                    Icon::new("line-height")
                                        .size(px(density.sizes().icon_small))
                                        .color(theme.text.secondary)
                                        .theme(theme.clone()),
                                )
                                .child(
                                    NumberInput::new("text-line-height", line_height, 1.0..=2048.0)
                                        .integer()
                                        .compact()
                                        .show_steppers(false)
                                        .show_label(false)
                                        .tooltip("Line height")
                                        .width(NumberInput::compact_digits_width(3, theme, density))
                                        .on_change({
                                            let view = view.clone();
                                            move |value, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.edit_active_text(cx, |text| {
                                                        text.line_height = value.max(1.0);
                                                        text.ensure_height_for_content();
                                                    });
                                                });
                                            }
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                ),
                        )
                        .into_any_element()
                }
            })
    }

    fn frame_bar(
        &self,
        id: ObjectId,
        frame: &duckx_core::Frame,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        ObjectBar::empty()
            .id("canvas-frame-bar")
            .section([
                self.toolbar_color("frame-fill", "Fill", TextChrome::FrameFill, frame.fill, cx),
                self.toolbar_color(
                    "frame-stroke",
                    "Stroke",
                    TextChrome::FrameStroke,
                    frame.stroke,
                    cx,
                ),
            ])
            .section([self.stroke_width_item(
                StrokeDashTarget::Object(id),
                StrokeTarget::Frame,
                StrokeFields {
                    stroke_width: frame.stroke_width,
                    border_dashed: frame.border_dashed,
                    border_dash_length: frame.border_dash_length,
                    border_dash_gap: frame.border_dash_gap,
                    stroke_align: None,
                },
                cx,
            )])
            .section([
                ObjectBarItem::number("frame-radius", frame.corner_radius, 0.0..=512.0)
                    .integer()
                    .icon("border-radius")
                    .tooltip("Corner radius")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_frame(cx, |frame| {
                                    frame.corner_radius = value.max(0.0);
                                });
                            });
                        }
                    }),
            ])
            .section([
                ObjectBarItem::icon_button("frame-update-from", "refresh")
                    .tooltip("Update from")
                    .tooltip_description("Update this container from its source .duckx file")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.update_frame_from_source(id, window, cx)
                            });
                        }
                    }),
                ObjectBarItem::icon_button("frame-update-to", "package-export")
                    .tooltip("Update to")
                    .tooltip_description("Write this container to its linked .duckx file")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| this.update_frame_to_source(id, window, cx));
                        }
                    }),
            ])
            .theme(theme.clone())
            .density(density)
    }

    fn color_palette_bar(
        &self,
        id: ObjectId,
        pal: &duckx_core::ColorPalette,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let active_swatch = self
            .color_palette_ui
            .active_swatch
            .and_then(|(oid, sid)| (oid == id).then_some(sid))
            .and_then(|sid| pal.swatches.iter().find(|s| s.id == sid))
            .or_else(|| pal.swatches.first());
        let active_id = active_swatch.map(|s| s.id);
        let active_color = active_swatch
            .map(|s| s.color)
            .unwrap_or(Rgba::new(0.5, 0.5, 0.5, 1.0));

        let mut bar = ObjectBar::empty().id("canvas-color-palette-bar");
        if active_id.is_some() {
            bar = bar.section([self.toolbar_color(
                "palette-swatch",
                "Swatch Color",
                TextChrome::PaletteSwatch,
                active_color,
                cx,
            )]);
        }
        let mut actions: Vec<ObjectBarItem> = Vec::new();
        if pal.swatches.len() < duckx_core::ColorPalette::MAX_SWATCHES {
            actions.push(
                ObjectBarItem::button("palette-add", "")
                    .icon("plus")
                    .tooltip("Add swatch")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let mut next_active = None;
                                this.edit_active_color_palette(cx, false, |pal| {
                                    let idx = pal.swatches.len();
                                    let col = Rgba::new(0.45, 0.72, 0.92, 1.0);
                                    if let Some(new_id) =
                                        pal.add_swatch(format!("Color {}", idx + 1), col)
                                    {
                                        next_active = Some((id, new_id));
                                        true
                                    } else {
                                        false
                                    }
                                });
                                if let Some(active) = next_active {
                                    this.color_palette_ui.active_swatch = Some(active);
                                }
                            });
                        }
                    })
                    .into(),
            );
        }
        if let Some(sid) = active_id
            && pal.swatches.len() > 1
        {
            actions.push(
                ObjectBarItem::button("palette-remove", "")
                    .icon("trash")
                    .tooltip("Remove swatch")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let mut next_active = None;
                                this.edit_active_color_palette(cx, false, |pal| {
                                    let removed = pal.remove_swatch(sid);
                                    if removed {
                                        next_active =
                                            Some(pal.swatches.first().map(|s| (id, s.id)));
                                    }
                                    removed
                                });
                                if let Some(active) = next_active {
                                    this.color_palette_ui.active_swatch = active;
                                }
                            });
                        }
                    })
                    .into(),
            );
        }
        if pal.swatches.len() > 1 {
            let reorder_active = self.color_palette_ui.reorder_mode == Some(id);
            actions.push(
                ObjectBarItem::icon_button("palette-reorder", "arrows-exchange")
                    .selected(reorder_active)
                    .tooltip(if reorder_active {
                        "Done reordering swatches"
                    } else {
                        "Reorder swatches"
                    })
                    .tooltip_description("Drag swatches to change their order only")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.picker = None;
                                if this.inline_edit.target.is_some() {
                                    this.finish_text_edit(window, cx);
                                }
                                if this.color_palette_ui.reorder_mode == Some(id) {
                                    this.color_palette_ui.reorder_mode = None;
                                } else {
                                    this.color_palette_ui.reorder_mode = Some(id);
                                }
                                cx.notify();
                            });
                        }
                    })
                    .into(),
            );
        }
        actions.push(
            ObjectBarItem::button("palette-save", "")
                .icon("device-floppy")
                .tooltip("Save to Palette Library")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.open_palette_save_modal_for_selection(None, cx);
                        });
                    }
                })
                .into(),
        );
        if !actions.is_empty() {
            bar = bar.section(actions);
        }
        bar
    }

    fn bookmark_bar(
        &self,
        bm: &Bookmark,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        ObjectBar::empty()
            .id("canvas-bookmark-bar")
            .section([
                self.toolbar_color(
                    "bm-ink",
                    "Text Color",
                    TextChrome::BookmarkInk,
                    bm.text_color,
                    cx,
                ),
                self.toolbar_color("bm-fill", "Fill", TextChrome::BookmarkFill, bm.fill, cx),
                self.toolbar_color(
                    "bm-stroke",
                    "Border",
                    TextChrome::BookmarkStroke,
                    bm.stroke,
                    cx,
                ),
            ])
            .section([
                ObjectBarItem::number("bm-size", bm.font_size, 6.0..=512.0)
                    .integer()
                    .icon("text-size")
                    .tooltip("Font size")
                    .on_change({
                        let view = view.clone();
                        move |value, window, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_bookmark(cx, |bm| {
                                    bm.set_font_size(value);
                                    bm.measure_and_apply_width(&mut GpuiTextMeasurer(window));
                                });
                            });
                        }
                    }),
                ObjectBarItem::number("bm-padding", bm.padding, 0.0..=128.0)
                    .integer()
                    .icon("box-padding")
                    .tooltip("Padding")
                    .on_change({
                        let view = view.clone();
                        move |value, window, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_bookmark(cx, |bm| {
                                    bm.set_padding(value);
                                    bm.measure_and_apply_width(&mut GpuiTextMeasurer(window));
                                });
                            });
                        }
                    }),
                ObjectBarItem::number("bm-radius", bm.corner_radius, 0.0..=512.0)
                    .integer()
                    .icon("border-radius")
                    .tooltip("Corner radius")
                    .on_change(move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_bookmark(cx, |bm| bm.set_corner_radius(value));
                        });
                    }),
            ])
            .theme(theme.clone())
            .density(density)
    }

    fn ascii_bar(
        &self,
        ascii: &AsciiArtboard,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        if self.session.context().mode() == EditorMode::EditAscii {
            let tool_btn = |btn_id: &'static str,
                            icon: &'static str,
                            tip: &'static str,
                            tool: AsciiEditTool| {
                let selected = self.ascii.tool == tool;
                let view = view.clone();
                ObjectBarItem::icon_button(btn_id, icon)
                    .selected(selected)
                    .tooltip(tip)
                    .on_click(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.ascii.tool = tool;
                            this.ascii.close_popovers();
                            if tool != AsciiEditTool::Text {
                                this.ascii.text_cursor = None;
                            }
                            cx.notify();
                        });
                    })
            };

            let transform_open = self.ascii.transform_popover_open;
            let mut transform_trigger =
                ObjectBarItem::icon_button("ascii-transform-btn", "dots")
                    .selected(transform_open)
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                let next = !this.ascii.transform_popover_open;
                                this.ascii.close_popovers();
                                this.ascii.transform_popover_open = next;
                                cx.notify();
                            });
                        }
                    });
            if !transform_open {
                transform_trigger = transform_trigger.tooltip("Transform & Clear");
            }
            let transform_popover =
                ObjectBarItem::popover_for("ascii-transform", transform_trigger)
                    .open(transform_open)
                    .placement(PopoverPlacement::BottomRight)
                    .frame(Frame::medium())
                    .on_close({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if this.ascii.transform_popover_open {
                                    this.ascii.transform_popover_open = false;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .content({
                        let view = view.clone();
                        move |theme, density| {
                            let mut col = Frame::small()
                                .transparent()
                                .theme(theme.clone())
                                .density(density);
                            let action = |id: &'static str,
                                          icon: &'static str,
                                          label: &'static str,
                                          f: fn(&mut Editor, &mut Context<Editor>)| {
                                let view = view.clone();
                                Button::new(label)
                                    .id(id)
                                    .icon(icon)
                                    .small()
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.ascii.transform_popover_open = false;
                                            f(this, cx);
                                        });
                                    })
                                    .theme(theme.clone())
                                    .density(density)
                            };
                            col = col
                                .child(action(
                                    "ascii-flip-h",
                                    "flip-horizontal",
                                    "Flip Horizontal",
                                    |this, cx| this.flip_active_ascii(true, cx),
                                ))
                                .child(action(
                                    "ascii-flip-v",
                                    "flip-vertical",
                                    "Flip Vertical",
                                    |this, cx| this.flip_active_ascii(false, cx),
                                ))
                                .child(action(
                                    "ascii-trim",
                                    "crop",
                                    "Trim Margins",
                                    Editor::trim_active_ascii,
                                ))
                                .child(action(
                                    "ascii-clear-all",
                                    "trash",
                                    "Clear Artboard",
                                    Editor::clear_active_ascii,
                                ));
                            col.into_any_element()
                        }
                    });

            let mut bar = ObjectBar::empty()
                .id("canvas-ascii-edit-bar")
                .section_with(|g| {
                    g.item(tool_btn(
                        "ascii-tool-select",
                        "pointer",
                        "Select / Move / Resize (V)",
                        AsciiEditTool::Select,
                    ))
                    .item(tool_btn(
                        "ascii-tool-rect",
                        "rectangle",
                        "Rectangle (R)",
                        AsciiEditTool::Rect,
                    ))
                    .item(tool_btn(
                        "ascii-tool-ellipse",
                        "circle",
                        "Ellipse (O)",
                        AsciiEditTool::Ellipse,
                    ))
                    .item(tool_btn(
                        "ascii-tool-diamond",
                        "diamond",
                        "Diamond (D)",
                        AsciiEditTool::Diamond,
                    ))
                    .item(tool_btn(
                        "ascii-tool-line",
                        "minus",
                        "Line (L)",
                        AsciiEditTool::Line,
                    ))
                    .item(tool_btn(
                        "ascii-tool-arrow",
                        "arrow-elbow-right",
                        "Arrow (A)",
                        AsciiEditTool::Arrow,
                    ))
                    .item(tool_btn(
                        "ascii-tool-text",
                        "letter-t",
                        "Text (T)",
                        AsciiEditTool::Text,
                    ))
                    .item(tool_btn(
                        "ascii-tool-table",
                        "table",
                        "Table",
                        AsciiEditTool::Table,
                    ))
                })
                .section_with(|g| {
                    g.item(
                        ObjectBarItem::icon_button("ascii-stamps-btn", "components")
                            .selected(self.ascii.stamps_modal_open)
                            .tooltip("UI Stamps & BIG Banner")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        let next = !this.ascii.stamps_modal_open;
                                        this.ascii.close_popovers();
                                        this.ascii.stamps_modal_open = next;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .item(
                        ObjectBarItem::icon_button("ascii-import-image", "photo-spark")
                            .selected(self.ascii.image_modal.is_some())
                            .tooltip("Image to ASCII")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        if let Some(id) = this.active_ascii_id() {
                                            this.open_ascii_image_modal_for_board(id, cx);
                                        }
                                    });
                                }
                            }),
                    )
                    .item(
                        ObjectBarItem::icon_button("ascii-layers-btn", "stack-2")
                            .selected(self.ascii.layers_modal_open)
                            .tooltip("ASCII Layers")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.ascii.layers_modal_open =
                                            !this.ascii.layers_modal_open;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .item(
                        ObjectBarItem::icon_button("ascii-grid-toggle", "grid-3x3")
                            .selected(ascii.show_grid)
                            .tooltip("Toggle cell grid")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.edit_selected_ascii(
                                            false,
                                            cx,
                                            AsciiArtboard::toggle_grid,
                                        );
                                    });
                                }
                            }),
                    )
                    .item(transform_popover)
                })
                .theme(theme.clone())
                .density(density);

            if let Some((_, lids)) = self.active_selected_ascii_layer_ids()
                && let Some(first_layer) = lids.last().and_then(|&lid| ascii.layer(lid)).cloned()
            {
                let is_multi = lids.len() > 1;
                let all_rects = lids.iter().all(|&lid| {
                    matches!(
                        ascii.layer(lid).map(|l| &l.kind),
                        Some(AsciiLayerKind::Rect { .. })
                    )
                });
                let all_fillable = lids.iter().all(|&lid| {
                    matches!(
                        ascii.layer(lid).map(|l| &l.kind),
                        Some(
                            AsciiLayerKind::Rect { .. }
                                | AsciiLayerKind::Ellipse { .. }
                                | AsciiLayerKind::Diamond { .. }
                                | AsciiLayerKind::Table { .. }
                                | AsciiLayerKind::Stamp { .. }
                        )
                    )
                });
                let layer = first_layer;
                let make_fill_popover = |cur_fill: AsciiFill| {
                    let fill_open = self.ascii.fill_popover_open;
                    let fill_mode = self.ascii.fill_picker_mode;
                    let fill_stop = self.ascii.fill_gradient_stop;
                    let last_solid = self.ascii.last_solid_fill.clone();
                    let last_gradient = self.ascii.last_gradient_fill.clone();
                    let icon = match &cur_fill {
                        AsciiFill::None => "droplet-off",
                        AsciiFill::Gradient { .. } => "droplet-half-2",
                        _ => "droplet",
                    };
                    let cur_is_grad = cur_fill.is_gradient();
                    let mut trigger = ObjectBarItem::icon_button("ascii-layer-fill-btn", icon)
                        .selected(fill_open)
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    let next = !this.ascii.fill_popover_open;
                                    this.ascii.close_popovers();
                                    this.ascii.fill_popover_open = next;
                                    if next {
                                        this.ascii.fill_picker_mode = if cur_is_grad {
                                            crate::editor::AsciiFillPickerMode::Gradient
                                        } else {
                                            crate::editor::AsciiFillPickerMode::Solid
                                        };
                                    }
                                    cx.notify();
                                });
                            }
                        });
                    if !fill_open {
                        trigger = trigger.tooltip(format!("Fill ({})", cur_fill.preview()));
                    }
                    ObjectBarItem::popover_for("ascii-layer-fill", trigger)
                        .open(fill_open)
                        .placement(PopoverPlacement::BottomLeft)
                        .frame(Frame::medium())
                        .on_close({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.ascii.fill_popover_open {
                                        this.ascii.fill_popover_open = false;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .content({
                            let view = view.clone();
                            let cur_fill = cur_fill.clone();
                            move |theme, density| {
                                crate::editor::build_ascii_fill_picker_content(
                                    view.clone(),
                                    cur_fill.clone(),
                                    fill_mode,
                                    fill_stop,
                                    last_solid.clone(),
                                    last_gradient.clone(),
                                    theme,
                                    density,
                                )
                            }
                        })
                };

                let make_full_stroke_popover = |cur_stroke: AsciiStroke| {
                    let stroke_open = self.ascii.stroke_popover_open;
                    let mut trigger =
                        ObjectBarItem::icon_button("ascii-layer-stroke-btn", "border-style")
                            .selected(stroke_open)
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        let next = !this.ascii.stroke_popover_open;
                                        this.ascii.close_popovers();
                                        this.ascii.stroke_popover_open = next;
                                        cx.notify();
                                    });
                                }
                            });
                    if !stroke_open {
                        trigger = trigger.tooltip(format!("Stroke ({})", cur_stroke.preview()));
                    }
                    ObjectBarItem::popover_for("ascii-layer-stroke", trigger)
                        .open(stroke_open)
                        .placement(PopoverPlacement::BottomLeft)
                        .frame(Frame::medium())
                        .on_close({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.ascii.stroke_popover_open {
                                        this.ascii.stroke_popover_open = false;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .content({
                            let view = view.clone();
                            move |theme, density| {
                                let mut col = Frame::small()
                                    .transparent()
                                    .theme(theme.clone())
                                    .density(density);
                                col = col.child(
                                    Button::new("∅ None")
                                        .id("ascii-stroke-none")
                                        .small()
                                        .ghost()
                                        .selected(cur_stroke == AsciiStroke::None)
                                        .on_click({
                                            let view = view.clone();
                                            move |_, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.ascii.stroke_popover_open = false;
                                                    this.edit_selected_ascii_layer(
                                                        false,
                                                        cx,
                                                        |l| match &mut l.kind {
                                                            AsciiLayerKind::Rect {
                                                                stroke, ..
                                                            }
                                                            | AsciiLayerKind::Line {
                                                                stroke, ..
                                                            } => {
                                                                *stroke = AsciiStroke::None;
                                                            }
                                                            _ => {}
                                                        },
                                                    );
                                                });
                                            }
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                );
                                for style in AsciiBoxStyle::ALL {
                                    let target = AsciiStroke::Box { style };
                                    col = col.child(
                                        div().font_family(MONO_FONT_FAMILY).child(
                                            Button::new(format!(
                                                "{} {}",
                                                style.preview(),
                                                style.label()
                                            ))
                                            .id(SharedString::from(format!(
                                                "ascii-stroke-box-{}",
                                                style.as_str()
                                            )))
                                            .small()
                                            .ghost()
                                            .selected(cur_stroke == target)
                                            .on_click({
                                                let view = view.clone();
                                                move |_, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.ascii.stroke_popover_open = false;
                                                        this.edit_selected_ascii_layer(
                                                            false,
                                                            cx,
                                                            |l| match &mut l.kind {
                                                                AsciiLayerKind::Rect {
                                                                    stroke,
                                                                    ..
                                                                }
                                                                | AsciiLayerKind::Line {
                                                                    stroke,
                                                                    ..
                                                                } => {
                                                                    *stroke = target;
                                                                }
                                                                _ => {}
                                                            },
                                                        );
                                                    });
                                                }
                                            })
                                            .theme(theme.clone())
                                            .density(density),
                                        ),
                                    );
                                }
                                let mut chars_row = div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(theme.frame.gap(FrameTier::Small)));
                                for (idx, ch) in ['#', '*', '=', '+', '@', '·', '█']
                                    .into_iter()
                                    .enumerate()
                                {
                                    let target = AsciiStroke::Char { ch };
                                    chars_row = chars_row.child(
                                        div().font_family(MONO_FONT_FAMILY).child(
                                            Button::new(ch.to_string())
                                                .id(SharedString::from(format!(
                                                    "ascii-stroke-ch-{idx}"
                                                )))
                                                .small()
                                                .ghost()
                                                .selected(cur_stroke == target)
                                                .on_click({
                                                    let view = view.clone();
                                                    move |_, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.ascii.stroke_popover_open = false;
                                                            this.edit_selected_ascii_layer(
                                                                false,
                                                                cx,
                                                                |l| match &mut l.kind {
                                                                    AsciiLayerKind::Rect {
                                                                        stroke,
                                                                        ..
                                                                    }
                                                                    | AsciiLayerKind::Line {
                                                                        stroke,
                                                                        ..
                                                                    } => {
                                                                        *stroke = target;
                                                                    }
                                                                    _ => {}
                                                                },
                                                            );
                                                        });
                                                    }
                                                })
                                                .theme(theme.clone())
                                                .density(density),
                                        ),
                                    );
                                }
                                col.child(chars_row).into_any_element()
                            }
                        })
                };

                let make_char_stroke_popover = |cur_char: Option<char>| {
                    let stroke_open = self.ascii.stroke_popover_open;
                    let tip = cur_char
                        .map(|c| format!("Outline ({c})"))
                        .unwrap_or_else(|| "Outline (None)".to_string());
                    let mut trigger =
                        ObjectBarItem::icon_button("ascii-layer-cstroke-btn", "border-style")
                            .selected(stroke_open)
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        let next = !this.ascii.stroke_popover_open;
                                        this.ascii.close_popovers();
                                        this.ascii.stroke_popover_open = next;
                                        cx.notify();
                                    });
                                }
                            });
                    if !stroke_open {
                        trigger = trigger.tooltip(tip);
                    }
                    ObjectBarItem::popover_for("ascii-layer-cstroke", trigger)
                        .open(stroke_open)
                        .placement(PopoverPlacement::BottomLeft)
                        .frame(Frame::medium())
                        .on_close({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.ascii.stroke_popover_open {
                                        this.ascii.stroke_popover_open = false;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .content({
                            let view = view.clone();
                            move |theme, density| {
                                let mut col = Frame::small()
                                    .transparent()
                                    .theme(theme.clone())
                                    .density(density);
                                col = col.child(
                                    Button::new("∅ None")
                                        .id("ascii-cstroke-none")
                                        .small()
                                        .ghost()
                                        .selected(cur_char.is_none())
                                        .on_click({
                                            let view = view.clone();
                                            move |_, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.ascii.stroke_popover_open = false;
                                                    this.edit_selected_ascii_layer(
                                                        false,
                                                        cx,
                                                        |l| match &mut l.kind {
                                                            AsciiLayerKind::Ellipse {
                                                                stroke,
                                                                ..
                                                            }
                                                            | AsciiLayerKind::Diamond {
                                                                stroke,
                                                                ..
                                                            } => {
                                                                *stroke = None;
                                                            }
                                                            _ => {}
                                                        },
                                                    );
                                                });
                                            }
                                        })
                                        .theme(theme.clone())
                                        .density(density),
                                );
                                let mut row = div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(theme.frame.gap(FrameTier::Small)));
                                for (idx, ch) in ['o', '●', '○', '#', '*', '+', '@', '·', '█']
                                    .into_iter()
                                    .enumerate()
                                {
                                    row = row.child(
                                        div().font_family(MONO_FONT_FAMILY).child(
                                            Button::new(ch.to_string())
                                                .id(SharedString::from(format!(
                                                    "ascii-cstroke-ch-{idx}"
                                                )))
                                                .small()
                                                .ghost()
                                                .selected(cur_char == Some(ch))
                                                .on_click({
                                                    let view = view.clone();
                                                    move |_, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.ascii.stroke_popover_open = false;
                                                            this.edit_selected_ascii_layer(
                                                                false,
                                                                cx,
                                                                |l| match &mut l.kind {
                                                                    AsciiLayerKind::Ellipse {
                                                                        stroke,
                                                                        ..
                                                                    }
                                                                    | AsciiLayerKind::Diamond {
                                                                        stroke,
                                                                        ..
                                                                    } => {
                                                                        *stroke = Some(ch);
                                                                    }
                                                                    _ => {}
                                                                },
                                                            );
                                                        });
                                                    }
                                                })
                                                .theme(theme.clone())
                                                .density(density),
                                        ),
                                    );
                                }
                                col.child(row).into_any_element()
                            }
                        })
                };

                let make_box_style_popover = |cur_style: AsciiBoxStyle| {
                    let stroke_open = self.ascii.stroke_popover_open;
                    let mut trigger =
                        ObjectBarItem::icon_button("ascii-layer-bstyle-btn", "border-all")
                            .selected(stroke_open)
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        let next = !this.ascii.stroke_popover_open;
                                        this.ascii.close_popovers();
                                        this.ascii.stroke_popover_open = next;
                                        cx.notify();
                                    });
                                }
                            });
                    if !stroke_open {
                        trigger =
                            trigger.tooltip(format!("Box style ({})", cur_style.label()));
                    }
                    ObjectBarItem::popover_for("ascii-layer-bstyle", trigger)
                        .open(stroke_open)
                        .placement(PopoverPlacement::BottomLeft)
                        .frame(Frame::medium())
                        .on_close({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.ascii.stroke_popover_open {
                                        this.ascii.stroke_popover_open = false;
                                        cx.notify();
                                    }
                                });
                            }
                        })
                        .content({
                            let view = view.clone();
                            move |theme, density| {
                                let mut col = Frame::small()
                                    .transparent()
                                    .theme(theme.clone())
                                    .density(density);
                                for style in AsciiBoxStyle::ALL {
                                    col = col.child(
                                        div().font_family(MONO_FONT_FAMILY).child(
                                            Button::new(format!(
                                                "{} {}",
                                                style.preview(),
                                                style.label()
                                            ))
                                            .id(SharedString::from(format!(
                                                "ascii-bstyle-{}",
                                                style.as_str()
                                            )))
                                            .small()
                                            .ghost()
                                            .selected(cur_style == style)
                                            .on_click({
                                                let view = view.clone();
                                                move |_, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.ascii.stroke_popover_open = false;
                                                        this.edit_selected_ascii_layer(
                                                            false,
                                                            cx,
                                                            |l| match &mut l.kind {
                                                                AsciiLayerKind::Table {
                                                                    style: st,
                                                                    ..
                                                                }
                                                                | AsciiLayerKind::Stamp {
                                                                    style: st,
                                                                    ..
                                                                } => {
                                                                    *st = style;
                                                                }
                                                                _ => {}
                                                            },
                                                        );
                                                    });
                                                }
                                            })
                                            .theme(theme.clone())
                                            .density(density),
                                        ),
                                    );
                                }
                                col.into_any_element()
                            }
                        })
                };

                bar = bar.section_with(|mut g| {
                    if is_multi && !all_rects {
                        if all_fillable {
                            let cur_fill = match &layer.kind {
                                AsciiLayerKind::Rect { fill, .. }
                                | AsciiLayerKind::Ellipse { fill, .. }
                                | AsciiLayerKind::Diamond { fill, .. }
                                | AsciiLayerKind::Table { fill, .. }
                                | AsciiLayerKind::Stamp { fill, .. } => fill.clone(),
                                _ => AsciiFill::None,
                            };
                            g = g.item(make_fill_popover(cur_fill));
                        }
                    } else {
                        match &layer.kind {
                            AsciiLayerKind::Rect {
                            fill,
                            stroke,
                            border_radius,
                            shadow,
                            merge_junctions,
                            ..
                        } => {
                            let rounded_on = *border_radius > 0
                                || matches!(
                                    stroke,
                                    AsciiStroke::Box {
                                        style: AsciiBoxStyle::Rounded
                                    }
                                );
                            g = g
                                .item(make_fill_popover(fill.clone()))
                                .item(make_full_stroke_popover(*stroke))
                                .item(
                                    ObjectBarItem::icon_button(
                                        "ascii-layer-radius",
                                        "border-radius",
                                    )
                                    .selected(rounded_on)
                                    .tooltip("Rounded corners")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Rect {
                                                        border_radius,
                                                        stroke,
                                                        ..
                                                    } = &mut l.kind
                                                    {
                                                        let is_rounded = *border_radius > 0
                                                            || matches!(
                                                                stroke,
                                                                AsciiStroke::Box {
                                                                    style: AsciiBoxStyle::Rounded
                                                                }
                                                            );
                                                        if is_rounded {
                                                            *border_radius = 0;
                                                            if matches!(
                                                                stroke,
                                                                AsciiStroke::Box {
                                                                    style: AsciiBoxStyle::Rounded
                                                                }
                                                            ) {
                                                                *stroke = AsciiStroke::Box {
                                                                    style: AsciiBoxStyle::Light,
                                                                };
                                                            }
                                                        } else {
                                                            *border_radius = 1;
                                                        }
                                                    }
                                                });
                                            });
                                        }
                                    }),
                                )
                                .item(
                                    ObjectBarItem::icon_button("ascii-layer-shadow", "shadow")
                                        .selected(*shadow)
                                        .tooltip("Drop shadow")
                                        .on_click({
                                            let view = view.clone();
                                            move |_, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.edit_selected_ascii_layer(
                                                        false,
                                                        cx,
                                                        |l| {
                                                            if let AsciiLayerKind::Rect {
                                                                shadow,
                                                                ..
                                                            } = &mut l.kind
                                                            {
                                                                *shadow = !*shadow;
                                                            }
                                                        },
                                                    );
                                                });
                                            }
                                        }),
                                )
                                .item(
                                    ObjectBarItem::icon_button(
                                        "ascii-layer-merge",
                                        "layers-intersect",
                                    )
                                    .selected(*merge_junctions)
                                    .tooltip("Merge box junctions")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Rect {
                                                        merge_junctions,
                                                        ..
                                                    } = &mut l.kind
                                                    {
                                                        *merge_junctions = !*merge_junctions;
                                                    }
                                                });
                                            });
                                        }
                                    }),
                                );
                        }
                        AsciiLayerKind::Ellipse { fill, stroke, .. }
                        | AsciiLayerKind::Diamond { fill, stroke, .. } => {
                            g = g
                                .item(make_fill_popover(fill.clone()))
                                .item(make_char_stroke_popover(*stroke));
                        }
                        AsciiLayerKind::Line {
                            stroke,
                            elbow,
                            arrow_start,
                            arrow_end,
                            ..
                        } => {
                            g = g
                                .item(make_full_stroke_popover(*stroke))
                                .item(
                                    ObjectBarItem::icon_button(
                                        "ascii-line-elbow",
                                        "arrow-elbow-right",
                                    )
                                    .selected(*elbow)
                                    .tooltip("Toggle 90° elbow")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Line { elbow, .. } =
                                                        &mut l.kind
                                                    {
                                                        *elbow = !*elbow;
                                                    }
                                                });
                                            });
                                        }
                                    }),
                                )
                                .item(
                                    ObjectBarItem::icon_button(
                                        "ascii-line-arrow-start",
                                        "arrow-left",
                                    )
                                    .selected(*arrow_start)
                                    .tooltip("Toggle start arrowhead")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Line {
                                                        arrow_start, ..
                                                    } = &mut l.kind
                                                    {
                                                        *arrow_start = !*arrow_start;
                                                    }
                                                });
                                            });
                                        }
                                    }),
                                )
                                .item(
                                    ObjectBarItem::icon_button(
                                        "ascii-line-arrow-end",
                                        "arrow-right",
                                    )
                                    .selected(*arrow_end)
                                    .tooltip("Toggle end arrowhead")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Line {
                                                        arrow_end, ..
                                                    } = &mut l.kind
                                                    {
                                                        *arrow_end = !*arrow_end;
                                                    }
                                                });
                                            });
                                        }
                                    }),
                                );
                        }
                        AsciiLayerKind::Text {
                            text,
                            align,
                            banner_font,
                            ..
                        } => {
                            let text_open = self.ascii.text_popover_open;
                            let cur_text = text.clone();
                            let cur_align = *align;
                            let cur_font = *banner_font;
                            let trigger =
                                ObjectBarItem::icon_button("ascii-layer-text-btn", "letter-t")
                                    .selected(text_open)
                                    .tooltip("Edit text & banner font")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                let next = !this.ascii.text_popover_open;
                                                this.ascii.close_popovers();
                                                this.ascii.text_popover_open = next;
                                                cx.notify();
                                            });
                                        }
                                    });
                            let pop = ObjectBarItem::popover_for("ascii-layer-text", trigger)
                                .open(text_open)
                                .placement(PopoverPlacement::BottomLeft)
                                .frame(Frame::medium())
                                .on_close({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            if this.ascii.text_popover_open {
                                                this.ascii.text_popover_open = false;
                                                cx.notify();
                                            }
                                        });
                                    }
                                })
                                .content({
                                    let view = view.clone();
                                    move |theme, density| {
                                        let mut align_row = Frame::small()
                                            .transparent()
                                            .row()
                                            .align_center()
                                            .theme(theme.clone())
                                            .density(density);
                                        for a in AsciiTextAlign::ALL {
                                            align_row = align_row.child(
                                                Button::new(a.label())
                                                    .id(SharedString::from(format!(
                                                        "ascii-txt-align-{}",
                                                        a.label()
                                                    )))
                                                    .small()
                                                    .ghost()
                                                    .selected(cur_align == a)
                                                    .on_click({
                                                        let view = view.clone();
                                                        move |_, cx| {
                                                            view.update(cx, |this, cx| {
                                                                this.edit_selected_ascii_layer(
                                                                    false,
                                                                    cx,
                                                                    |l| {
                                                                        if let AsciiLayerKind::Text {
                                                                            align,
                                                                            ..
                                                                        } = &mut l.kind
                                                                        {
                                                                            *align = a;
                                                                        }
                                                                    },
                                                                );
                                                            });
                                                        }
                                                    })
                                                    .theme(theme.clone())
                                                    .density(density),
                                            );
                                        }

                                        let mut font_row = Frame::small()
                                            .transparent()
                                            .row()
                                            .align_center()
                                            .theme(theme.clone())
                                            .density(density);
                                        font_row = font_row.child(
                                            Button::new("Plain")
                                                .id("ascii-txt-font-plain")
                                                .small()
                                                .ghost()
                                                .selected(cur_font.is_none())
                                                .on_click({
                                                    let view = view.clone();
                                                    move |_, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.edit_selected_ascii_layer(
                                                                false,
                                                                cx,
                                                                |l| {
                                                                    if let AsciiLayerKind::Text {
                                                                        banner_font,
                                                                        ..
                                                                    } = &mut l.kind
                                                                    {
                                                                        *banner_font = None;
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    }
                                                })
                                                .theme(theme.clone())
                                                .density(density),
                                        );
                                        for f in AsciiBannerFont::ALL {
                                            font_row = font_row.child(
                                                Button::new(f.label())
                                                    .id(SharedString::from(format!(
                                                        "ascii-txt-font-{}",
                                                        f.as_str()
                                                    )))
                                                    .small()
                                                    .ghost()
                                                    .selected(cur_font == Some(f))
                                                    .on_click({
                                                        let view = view.clone();
                                                        move |_, cx| {
                                                            view.update(cx, |this, cx| {
                                                                this.edit_selected_ascii_layer(
                                                                    false,
                                                                    cx,
                                                                    |l| {
                                                                        if let AsciiLayerKind::Text {
                                                                            banner_font,
                                                                            ..
                                                                        } = &mut l.kind
                                                                        {
                                                                            *banner_font = Some(f);
                                                                        }
                                                                    },
                                                                );
                                                            });
                                                        }
                                                    })
                                                    .theme(theme.clone())
                                                    .density(density),
                                            );
                                        }

                                        Column::new()
                                            .fill()
                                            .gap_small()
                                            .theme(theme.clone())
                                            .density(density)
                                            .child(
                                                TextInput::new(
                                                    "ascii-layer-text-input",
                                                    cur_text.clone(),
                                                )
                                                .compact()
                                                .on_change({
                                                    let view = view.clone();
                                                    move |val, _, cx| {
                                                        view.update(cx, |this, cx| {
                                                            this.edit_selected_ascii_layer(
                                                                true,
                                                                cx,
                                                                |l| {
                                                                    if let AsciiLayerKind::Text {
                                                                        text,
                                                                        ..
                                                                    } = &mut l.kind
                                                                    {
                                                                        *text = val.clone();
                                                                    }
                                                                },
                                                            );
                                                        });
                                                    }
                                                })
                                                .theme(theme.clone())
                                                .density(density),
                                            )
                                            .child(align_row)
                                            .child(font_row)
                                            .into_any_element()
                                    }
                                });
                            g = g.item(pop);
                        }
                        AsciiLayerKind::Table { style, fill, .. }
                        | AsciiLayerKind::Stamp { style, fill, .. } => {
                            g = g
                                .item(make_fill_popover(fill.clone()))
                                .item(make_box_style_popover(*style));
                        }
                        AsciiLayerKind::Image {
                            transparent_spaces, ..
                        } => {
                            g = g.item(
                                ObjectBarItem::icon_button("ascii-img-transparent", "droplet-off")
                                    .selected(*transparent_spaces)
                                    .tooltip("Transparent spaces")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_selected_ascii_layer(false, cx, |l| {
                                                    if let AsciiLayerKind::Image {
                                                        transparent_spaces,
                                                        ..
                                                    } = &mut l.kind
                                                    {
                                                        *transparent_spaces = !*transparent_spaces;
                                                    }
                                                });
                                            });
                                        }
                                    }),
                            );
                        }
                        AsciiLayerKind::Paint { .. } => {}
                        }
                    }
                    g.item(
                        ObjectBarItem::icon_button("ascii-bar-layer-dup", "copy-plus")
                            .tooltip("Duplicate Layer (Ctrl+D)")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.duplicate_selected_ascii_layer(cx);
                                    });
                                }
                            }),
                    )
                    .item(
                        ObjectBarItem::icon_button("ascii-bar-layer-del", "trash")
                            .tooltip("Delete Layer (Del)")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.delete_selected_ascii_layer(cx);
                                    });
                                }
                            }),
                    )
                });
            }

            return bar;
        }

        let export_open = self.ascii.export_popover_open;
        let mut export_trigger = ObjectBarItem::icon_button("ascii-export-btn", "copy")
            .selected(export_open)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        let next = !this.ascii.export_popover_open;
                        this.ascii.close_popovers();
                        this.ascii.export_popover_open = next;
                        cx.notify();
                    });
                }
            });
        if !export_open {
            export_trigger = export_trigger.tooltip("Copy / Export ASCII…");
        }
        let export_popover = ObjectBarItem::popover_for("ascii-export", export_trigger)
            .open(export_open)
            .placement(PopoverPlacement::BottomRight)
            .frame(Frame::medium())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.ascii.export_popover_open {
                            this.ascii.export_popover_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content({
                let view = view.clone();
                move |theme, density| {
                    let mut col = Frame::small()
                        .transparent()
                        .theme(theme.clone())
                        .density(density);
                    for format in AsciiExportFormat::ALL {
                        let btn = Button::new(format.label())
                            .id(SharedString::from(format!(
                                "ascii-export-{}",
                                format.as_str()
                            )))
                            .icon(format.icon())
                            .small()
                            .ghost()
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.ascii.export_popover_open = false;
                                        this.copy_active_ascii_as(format, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density);
                        col = col.child(btn);
                    }
                    col.into_any_element()
                }
            });

        ObjectBar::empty()
            .id("canvas-ascii-bar")
            .section([
                ObjectBarItem::icon_button("ascii-enter-edit", "pencil")
                    .tooltip("Edit Ascii Art (Tab / Double-click)")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(id) = this.active_ascii_id() {
                                    this.enter_ascii_edit_mode(id);
                                    cx.notify();
                                }
                            });
                        }
                    }),
                ObjectBarItem::icon_button("ascii-img-convert", "photo-spark")
                    .selected(self.ascii.image_modal.is_some())
                    .tooltip("Image to ASCII")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                if let Some(id) = this.active_ascii_id() {
                                    this.open_ascii_image_modal_for_board(id, cx);
                                }
                            });
                        }
                    }),
                ObjectBarItem::icon_button("ascii-layers-obj", "stack-2")
                    .selected(self.ascii.layers_modal_open)
                    .tooltip("ASCII Layers")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.ascii.layers_modal_open = !this.ascii.layers_modal_open;
                                cx.notify();
                            });
                        }
                    }),
                ObjectBarItem::icon_button("ascii-theme", ascii.theme.toggle_icon())
                    .tooltip(if matches!(ascii.theme, DocumentTheme::Dark) {
                        "Switch to Light theme"
                    } else {
                        "Switch to Dark theme"
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_selected_ascii(false, cx, AsciiArtboard::toggle_theme);
                            });
                        }
                    }),
                ObjectBarItem::icon_button("ascii-grid", "grid-3x3")
                    .selected(ascii.show_grid)
                    .tooltip("Toggle cell grid")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_selected_ascii(false, cx, AsciiArtboard::toggle_grid);
                            });
                        }
                    }),
            ])
            .section([
                ObjectBarItem::number(
                    "ascii-font-size",
                    ascii.font_size,
                    AsciiArtboard::MIN_FONT_SIZE..=AsciiArtboard::MAX_FONT_SIZE,
                )
                .integer()
                .icon("text-size")
                .tooltip("Font size")
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_selected_ascii(true, cx, |board| board.set_font_size(value));
                        });
                    }
                }),
                ObjectBarItem::number(
                    "ascii-grid-cols",
                    ascii.grid_width as f32,
                    4.0..=AsciiArtboard::MAX_GRID_DIM as f32,
                )
                .integer()
                .icon("arrows-horizontal")
                .tooltip("Grid columns")
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            let cols = value.round().clamp(4.0, AsciiArtboard::MAX_GRID_DIM as f32)
                                as usize;
                            this.edit_selected_ascii(true, cx, |board| {
                                board.resize_grid(cols, board.grid_height);
                            });
                        });
                    }
                }),
                ObjectBarItem::number(
                    "ascii-grid-rows",
                    ascii.grid_height as f32,
                    3.0..=AsciiArtboard::MAX_GRID_DIM as f32,
                )
                .integer()
                .icon("arrows-vertical")
                .tooltip("Grid rows")
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            let rows = value.round().clamp(3.0, AsciiArtboard::MAX_GRID_DIM as f32)
                                as usize;
                            this.edit_selected_ascii(true, cx, |board| {
                                board.resize_grid(board.grid_width, rows);
                            });
                        });
                    }
                }),
            ])
            .section_with(|g| {
                g.item(
                    ObjectBarItem::icon_button("ascii-trim-obj", "crop")
                        .tooltip("Trim empty margins")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.trim_active_ascii(cx);
                                });
                            }
                        }),
                )
                .item(export_popover)
            })
            .theme(theme.clone())
            .density(density)
    }

    fn comic_grid_bar(
        &self,
        grid: &ComicGrid,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let editing = self.is_comic_edit_mode();
        let selected_leaf = editing
            .then_some(self.comic.selected_leaf)
            .flatten()
            .filter(|&leaf_id| grid.has_leaf(leaf_id));
        let layouts_open = self.comic.layout_popover_open;

        let mut layout_trigger = ObjectBarItem::icon_button("comic-layout-btn", "layout-grid")
            .selected(layouts_open)
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.picker = None;
                        this.stroke_dash_open = None;
                        this.text_bar.close_popovers();
                        this.styles.presets_open = false;
                        this.styles.preset_context_menu = None;
                        this.comic.layout_popover_open = !this.comic.layout_popover_open;
                        cx.notify();
                    });
                }
            });
        if !layouts_open {
            layout_trigger = layout_trigger.tooltip("Layout presets");
        }
        let layout_popover = ObjectBarItem::popover_for("comic-layout-presets", layout_trigger)
            .open(layouts_open)
            .placement(PopoverPlacement::BottomLeft)
            .frame(Frame::medium())
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.comic.layout_popover_open {
                            this.comic.layout_popover_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content({
                let view = view.clone();
                move |theme, density| {
                    let mut col = Frame::small()
                        .transparent()
                        .theme(theme.clone())
                        .density(density);
                    for preset in ALL_COMIC_LAYOUT_PRESETS {
                        let btn = Button::new(preset.label())
                            .id(SharedString::from(format!("comic-preset-{}", preset.id())))
                            .small()
                            .ghost()
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.apply_comic_layout_preset(preset, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density);
                        col = col.child(btn);
                    }
                    col.into_any_element()
                }
            });

        let mut bar = ObjectBar::empty()
            .id("canvas-comic-grid-bar")
            .section_with(|mut g| {
                g = g.item(
                    ObjectBarItem::icon_button("comic-edit-mode", "layout-collage")
                        .selected(editing)
                        .tooltip(if editing {
                            "Done editing (Esc)"
                        } else {
                            "Edit panels (Tab)"
                        })
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    if this.is_comic_edit_mode() {
                                        this.exit_comic_edit_mode();
                                    } else if let Some(id) = this.active_comic_grid_id() {
                                        this.enter_comic_edit_mode(id);
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                );
                if editing {
                    g = g
                        .item(
                            ObjectBarItem::icon_button("comic-tool-split", "cut")
                                .selected(self.comic.tool == ComicEditTool::Split)
                                .tooltip("Split & adjust seams")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.comic.tool = ComicEditTool::Split;
                                            this.comic.pending_image_pick = false;
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .item(
                            ObjectBarItem::icon_button("comic-tool-move", "arrows-move")
                                .selected(self.comic.tool == ComicEditTool::Move)
                                .tooltip("Pan & zoom panel image")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.comic.tool = ComicEditTool::Move;
                                            this.comic.pending_image_pick = false;
                                            cx.notify();
                                        });
                                    }
                                }),
                        );
                }
                g.item(layout_popover).item(
                    ObjectBarItem::icon_button("comic-quick-text", "bubble-text")
                        .tooltip("Add dialogue text")
                        .on_click({
                            let view = view.clone();
                            move |window, cx| {
                                view.update(cx, |this, cx| {
                                    this.add_quick_comic_text(window, cx);
                                });
                            }
                        }),
                )
            });

        if editing && (self.comic.selected_cut.is_some() || selected_leaf.is_some()) {
            bar = bar.section_with(|mut g| {
                if self.comic.selected_cut.is_some() {
                    g = g.item(
                        ObjectBarItem::icon_button("comic-delete-cut", "trash")
                            .tooltip("Delete cut (Del)")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        let _ = this.delete_selected_comic_cut(cx);
                                    });
                                }
                            }),
                    );
                }
                if let Some(leaf_id) = selected_leaf {
                    if grid.leaf_fill(leaf_id).is_some() {
                        g = g.item(
                            ObjectBarItem::icon_button("comic-reset-panel-fill", "paint-off")
                                .tooltip("Reset panel fill")
                                .on_click({
                                    let view = view.clone();
                                    move |_, cx| {
                                        view.update(cx, |this, cx| {
                                            this.edit_active_comic_grid(false, cx, |g| {
                                                g.set_leaf_fill(leaf_id, None);
                                            });
                                        });
                                    }
                                }),
                        );
                    }
                    g = g.item(
                        ObjectBarItem::icon_button("comic-pick-image", "photo")
                            .selected(self.comic.pending_image_pick)
                            .tooltip("Pick image from canvas (or drop image onto panel)")
                            .on_click({
                                let view = view.clone();
                                move |_, cx| {
                                    view.update(cx, |this, cx| {
                                        this.comic.pending_image_pick =
                                            !this.comic.pending_image_pick;
                                        cx.notify();
                                    });
                                }
                            }),
                    );
                    if grid.leaf_image(leaf_id).is_some() {
                        g = g
                            .item(
                                ObjectBarItem::icon_button("comic-copy-image", COPY_IMAGE_ICON)
                                    .tooltip("Copy panel image (Ctrl+Shift+V pastes in place)")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                let _ = this.copy_selected_comic_panel_image(cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                ObjectBarItem::icon_button("comic-reset-view", "zoom-reset")
                                    .tooltip("Reset image pan & zoom")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_active_comic_grid(false, cx, |g| {
                                                    g.reset_leaf_view(leaf_id);
                                                });
                                            });
                                        }
                                    }),
                            )
                            .item(
                                ObjectBarItem::icon_button("comic-clear-image", "photo-off")
                                    .tooltip("Remove panel image")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.edit_active_comic_grid(false, cx, |g| {
                                                    g.set_leaf_image(leaf_id, None);
                                                });
                                            });
                                        }
                                    }),
                            );
                    }
                }
                g
            });
        }

        let (fill_color, fill_tooltip) = if let Some(leaf_id) = selected_leaf {
            (grid.effective_leaf_fill(leaf_id), "Selected panel fill")
        } else if grid.has_leaf_fill_overrides() {
            (grid.fill, "All panels fill")
        } else {
            (grid.fill, "Panel fill")
        };

        bar.section([
            self.toolbar_color(
                "comic-fill",
                fill_tooltip,
                TextChrome::ComicFill,
                fill_color,
                cx,
            ),
            self.toolbar_color(
                "comic-stroke",
                "Panel border",
                TextChrome::ComicStroke,
                grid.stroke,
                cx,
            ),
        ])
        .section([
            ObjectBarItem::number(
                "comic-border-width",
                grid.border_width,
                0.0..=ComicGrid::MAX_BORDER_WIDTH,
            )
            .integer()
            .icon("border-outer")
            .tooltip("Border width")
            .on_change({
                let view = view.clone();
                move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.edit_selected_comic_grids(true, cx, |g| {
                            g.set_border_width(value);
                            if value > 0.001 && g.stroke.a <= 0.001 {
                                g.stroke = DEFAULT_STROKE;
                            }
                        });
                    });
                }
            }),
            ObjectBarItem::number(
                "comic-corner-radius",
                grid.corner_radius,
                0.0..=ComicGrid::MAX_CORNER_RADIUS,
            )
            .integer()
            .icon("border-radius")
            .tooltip("Corner radius")
            .on_change({
                let view = view.clone();
                move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.edit_selected_comic_grids(true, cx, |g| {
                            g.set_corner_radius(value);
                        });
                    });
                }
            }),
            ObjectBarItem::number("comic-gap", grid.gap, 0.0..=ComicGrid::MAX_GAP)
                .integer()
                .icon("spacing-horizontal")
                .tooltip("Panel gap")
                .on_change(move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.edit_selected_comic_grids(true, cx, |g| {
                            g.set_gap(value);
                        });
                    });
                }),
        ])
        .theme(theme.clone())
        .density(density)
    }

    fn image_flip_bar_items(
        &self,
        ids: Vec<ObjectId>,
        cx: &mut Context<Self>,
    ) -> Vec<ObjectBarItem> {
        if ids.is_empty() {
            return Vec::new();
        }
        let view = cx.entity();
        let single = ids.len() == 1;
        let horizontal_ids = ids.clone();
        let vertical_ids = ids;
        vec![
            ObjectBarItem::icon_button("image-flip-horizontal", "flip-horizontal")
                .tooltip("Flip horizontal")
                .tooltip_description("Mirror the image left to right")
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            if single {
                                if let Some(id) = horizontal_ids.first().copied() {
                                    this.flip_image_horizontal(id, window, cx);
                                }
                            } else {
                                this.flip_selected_images_horizontal(window, cx);
                            }
                        });
                    }
                })
                .into(),
            ObjectBarItem::icon_button("image-flip-vertical", "flip-vertical")
                .tooltip("Flip vertical")
                .tooltip_description("Mirror the image top to bottom")
                .on_click(move |window, cx| {
                    view.update(cx, |this, cx| {
                        if single {
                            if let Some(id) = vertical_ids.first().copied() {
                                this.flip_image_vertical(id, window, cx);
                            }
                        } else {
                            this.flip_selected_images_vertical(window, cx);
                        }
                    });
                })
                .into(),
        ]
    }

    fn animated_image_bar(
        &self,
        id: ObjectId,
        anim: &duckx_core::AnimatedImage,
        _theme: &Theme,
        _density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        if self.session.selection().len() != 1 {
            return None;
        }
        let view = cx.entity();
        let frame_count = self
            .animated
            .gallery
            .frame_count(anim.asset)
            .unwrap_or(1)
            .max(1);
        let active_frame = self
            .animated
            .gallery
            .active_frame_index(id, anim.asset, anim.current_frame);
        let opacity = duckx_core::AnimatedImage::clamp_opacity(anim.opacity);

        let playback_sec: Vec<ObjectBarItem> = vec![
            ObjectBarItem::icon_button(
                "anim-play-pause",
                if anim.playing {
                    "player-pause"
                } else {
                    "player-play"
                },
            )
            .selected(!anim.playing)
            .tooltip(if anim.playing { "Pause" } else { "Play" })
            .tooltip_description("Toggle animation playback")
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_animated_image_playback(id, cx);
                    });
                }
            })
            .into(),
            ObjectBarItem::icon_button("anim-prev-frame", "player-skip-back")
                .tooltip("Previous Frame")
                .tooltip_description("Pause and step backward one frame")
                .disabled(frame_count <= 1)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.step_animated_image_frame(id, -1, cx);
                        });
                    }
                })
                .into(),
            ObjectBarItem::number(
                "anim-frame",
                (active_frame + 1) as f32,
                1.0..=(frame_count as f32),
            )
            .integer()
            .icon("keyframes")
            .tooltip("Frame")
            .tooltip_description(format!(
                "Frame {} of {frame_count} · Drag or type to jump",
                active_frame + 1
            ))
            .on_change({
                let view = view.clone();
                move |value, _, cx| {
                    view.update(cx, |this, cx| {
                        this.set_animated_image_frame_1based(id, value, cx);
                    });
                }
            })
            .into(),
            ObjectBarItem::icon_button("anim-next-frame", "player-skip-forward")
                .tooltip("Next Frame")
                .tooltip_description("Pause and step forward one frame")
                .disabled(frame_count <= 1)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.step_animated_image_frame(id, 1, cx);
                        });
                    }
                })
                .into(),
        ];

        let actions_sec: Vec<ObjectBarItem> = vec![
            ObjectBarItem::icon_button("anim-extract-frame", "photo-plus")
                .tooltip("Extract Frame")
                .tooltip_description(
                    "Extract the current frame as a static image for cropping, flipping, or masking",
                )
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.extract_animated_image_frame(id, cx);
                        });
                    }
                })
                .into(),
            ObjectBarItem::number("anim-opacity", (opacity * 100.0).round(), 0.0..=100.0)
                .integer()
                .icon("opacity")
                .tooltip("Opacity")
                .tooltip_description("Animation opacity (0–100%)")
                .on_change({
                    let view = view.clone();
                    move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_animated_image(true, cx, |item| {
                                item.opacity = (value / 100.0).clamp(0.0, 1.0);
                            });
                        });
                    }
                })
                .into(),
            ObjectBarItem::icon_button("anim-save", "device-floppy")
                .tooltip("Save To…")
                .tooltip_description("Save the original animated image file")
                .on_click({
                    let view = view.clone();
                    move |window, cx| {
                        view.update(cx, |this, cx| {
                            this.save_animated_image_object(id, window, cx);
                        });
                    }
                })
                .into(),
            self.embed_link_item(id, cx).into(),
        ];

        let bar = self.with_object_bar_copy_ref_section(
            ObjectBar::empty().id("canvas-animated-image-bar"),
            id,
            cx,
        );
        Some(bar.section(playback_sec).section(actions_sec))
    }

    fn image_bar(
        &self,
        id: ObjectId,
        bento_image_count: usize,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> Option<ObjectBar> {
        let single = self.session.selection().len() == 1;
        if !single && bento_image_count < 2 {
            return None;
        }
        let view = cx.entity();
        let mut bar = ObjectBar::empty().id("canvas-image-bar");
        if single {
            bar = self.with_object_bar_copy_ref_section(bar, id, cx);
            let opacity = match self.session.document().object_payload(id) {
                Some(Payload::Image(image)) => duckx_core::Image::clamp_opacity(image.opacity),
                _ => 1.0,
            };
            let mut actions = Vec::new();
            actions.push(
                ObjectBarItem::number("image-opacity", (opacity * 100.0).round(), 0.0..=100.0)
                    .integer()
                    .icon("opacity")
                    .tooltip("Opacity")
                    .tooltip_description("Image opacity (0–100%)")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_image(true, cx, |image| {
                                    image.opacity = (value / 100.0).clamp(0.0, 1.0);
                                });
                            });
                        }
                    })
                    .into(),
            );
            actions.push(
                ObjectBarItem::icon_button("image-crop", "crop")
                    .tooltip("Crop Image")
                    .tooltip_description(
                        "Crop a region into a new image · Crop Here replaces the original",
                    )
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.begin_crop(id, window, cx);
                            });
                        }
                    })
                    .into(),
            );
            actions.push(
                ObjectBarItem::icon_button("image-copy", COPY_IMAGE_ICON)
                    .tooltip("Copy Image")
                    .tooltip_description("Copy image to system clipboard")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.copy_image_to_system_clipboard(id, cx);
                            });
                        }
                    })
                    .into(),
            );
            actions.push(
                ObjectBarItem::icon_button("image-save", "device-floppy")
                    .tooltip("Save To…")
                    .tooltip_description("Export this image to a file")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.save_image_object(id, window, cx);
                            });
                        }
                    })
                    .into(),
            );
            let extract_busy = self.text_extract_busy(id);
            let extract_open = self.text_extract_modal_open_for(id);
            let extract_summary = self.text_extract_engine_summary();
            actions.push(
                ObjectBarItem::icon_button("image-extract-text", "text-scan-2")
                    .selected(extract_open || extract_busy)
                    .tooltip(if extract_busy {
                        "Extracting text…"
                    } else {
                        "Extract Text"
                    })
                    .tooltip_description(format!("OCR engine: {extract_summary}"))
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.open_text_extract_modal(id, cx);
                            });
                        }
                    })
                    .into(),
            );
            actions.push(
                ObjectBarItem::icon_button("image-to-ascii", "photo-spark")
                    .selected(self.ascii.image_modal.is_some())
                    .tooltip("Convert to ASCII")
                    .tooltip_description("Convert this image into an Ascii Artboard")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.open_ascii_image_modal_for_image(id, cx);
                            });
                        }
                    })
                    .into(),
            );
            actions.extend(self.image_flip_bar_items(vec![id], cx));
            actions.push(self.rect_from_bounds_item(id, cx).into());
            actions.push(self.embed_link_item(id, cx).into());
            let pip_active = self.pip_is_active(id);
            let pip_locked = pip_active && self.pip_is_locked(id, cx);
            actions.push(
                ObjectBarItem::icon_button("image-pip", "picture-in-picture")
                    .selected(pip_active)
                    .tooltip(if pip_active {
                        "Close Picture-in-Picture"
                    } else {
                        "Picture-in-Picture"
                    })
                    .tooltip_description("Pin this image in a floating always-on-top window")
                    .on_click({
                        let view = view.clone();
                        move |window, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_pip_overlay(id, None, window, cx);
                            });
                        }
                    })
                    .into(),
            );
            if pip_active {
                actions.push(
                    ObjectBarItem::icon_button(
                        "image-pip-lock",
                        if pip_locked { "lock" } else { "lock-open" },
                    )
                    .selected(pip_locked)
                    .tooltip(if pip_locked {
                        "Unlock PIP"
                    } else {
                        "Lock PIP (Click-through)"
                    })
                    .tooltip_description("Toggle click-through lock on the floating PIP window")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.toggle_pip_lock(id, cx);
                            });
                        }
                    })
                    .into(),
                );
            }
            bar = bar.section(actions);
        } else {
            bar = bar.section(self.image_flip_bar_items(self.selected_image_ids_for_bento(), cx));
        }
        if bento_image_count >= 2 {
            bar = bar.section([self.bento_grid_item(cx)]);
        }
        Some(bar.theme(theme.clone()).density(density))
    }

    fn svg_bar(
        &self,
        active_id: ObjectId,
        svg: &duckx_core::Svg,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let items: [ObjectBarItem; 3] = [
            ObjectBarItem::icon_button("svg-preserve-colors", "palette")
                .selected(svg.preserve_colors)
                .tooltip("Use original colors")
                .tooltip_description("Toggle between original SVG colors and single-color tint")
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_svg(false, cx, |s| {
                                s.preserve_colors = !s.preserve_colors;
                            });
                        });
                    }
                })
                .into(),
            self.toolbar_color("svg-color", "Color", TextChrome::SvgColor, svg.color, cx)
                .into(),
            ObjectBarItem::icon_button("svg-to-paths", "vector-bezier")
                .tooltip("Convert to editable paths")
                .on_click(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.convert_active_svg_to_paths(active_id, cx);
                    });
                })
                .into(),
        ];
        let mut bar = ObjectBar::empty().id("canvas-svg-bar").section(items);
        if self.session.selection().len() == 1 {
            bar = bar.section([self.embed_link_item(active_id, cx)]);
        }
        bar.theme(theme.clone()).density(density)
    }

    fn rect_from_bounds_item(&self, id: ObjectId, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.rect_bounds_open_for(id);
        let padding = self.rect_bounds_padding();
        ObjectBarItem::popover("rect-from-bounds", "rectangle")
            .selected(open)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .tooltip("Rectangle from Bounds")
            .tooltip_description("Create a rectangle sized to this image, with padding")
            .dismiss_on_outside_click(false)
            .frame(Frame::medium().row().align_center())
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.toggle_rectangle_from_bounds(id, cx);
                    });
                }
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.cancel_rectangle_from_bounds() {
                            cx.notify();
                        }
                    });
                }
            })
            .content(move |theme, density| {
                Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Icon::new("box-padding")
                            .size(px(density.sizes().icon_small))
                            .color(theme.text.secondary)
                            .theme(theme.clone()),
                    )
                    .child(
                        NumberInput::new("rect-bounds-padding", padding, -2000.0..=2000.0)
                            .integer()
                            .compact()
                            .show_steppers(false)
                            .show_label(false)
                            .tooltip("Padding")
                            .width(NumberInput::compact_digits_width(5, theme, density))
                            .on_change({
                                let view = view.clone();
                                move |value, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_rect_bounds_padding(value, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    )
                    .into_any_element()
            })
    }

    fn bento_grid_item(&self, cx: &mut Context<Self>) -> ObjectBarPopover {
        let view = cx.entity();
        let open = self.bento.popover_open;
        let gap_value = self.bento_gap();
        let active_pattern = self.bento_pattern();

        ObjectBarItem::popover("bento-grid-popover", "layout-grid")
            .selected(open)
            .open(open)
            .placement(PopoverPlacement::BottomLeft)
            .tooltip("Bento Grid")
            .tooltip_description("Arrange selected images into a balanced collage")
            .frame(Frame::medium().row().align_center())
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.bento.popover_open {
                            this.close_bento_arrange_popover(cx);
                        } else {
                            this.open_bento_arrange_popover(cx);
                        }
                    });
                }
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.close_bento_arrange_popover(cx);
                    });
                }
            })
            .content(move |theme, density| {
                let mut pattern_buttons = Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density);
                for pattern in ALL_BENTO_PATTERNS {
                    let view = view.clone();
                    pattern_buttons = pattern_buttons.child(
                        Button::icon_square(pattern.icon())
                            .id(format!("bento-pattern-{}", pattern.id()))
                            .small()
                            .selected(pattern == active_pattern)
                            .tooltip(format!("{} — {}", pattern.label(), pattern.description()))
                            .on_click(move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_bento_pattern(pattern, cx);
                                });
                            })
                            .theme(theme.clone())
                            .density(density),
                    );
                }

                let gap_group = Frame::small()
                    .transparent()
                    .row()
                    .align_center()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Icon::new("spacing-horizontal")
                            .size(px(density.sizes().icon_small))
                            .color(theme.text.secondary)
                            .theme(theme.clone()),
                    )
                    .child(
                        NumberInput::new("bento-gap-input", gap_value, 0.0..=512.0)
                            .integer()
                            .compact()
                            .show_steppers(false)
                            .show_label(false)
                            .tooltip("Gap")
                            .width(NumberInput::compact_digits_width(3, theme, density))
                            .on_change({
                                let view = view.clone();
                                move |value, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_bento_gap(value, cx);
                                    });
                                }
                            })
                            .theme(theme.clone())
                            .density(density),
                    );

                Row::new()
                    .gap_medium()
                    .align_center(true)
                    .theme(theme.clone())
                    .density(density)
                    .child(pattern_buttons)
                    .child(
                        Divider::vertical()
                            .length(px(density.sizes().chip))
                            .theme(theme.clone()),
                    )
                    .child(gap_group)
                    .into_any_element()
            })
    }

    fn code_bar(
        &self,
        code: &CodeBlock,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let languages: Vec<DropdownOption> = duckx_core::CODE_LANGUAGES
            .iter()
            .map(|lang| {
                DropdownOption::new(lang.id, lang.label).trailing(format!(".{}", lang.default_ext))
            })
            .collect();
        let selected_lang = duckx_core::normalize_code_language(code.language.as_ref());
        ObjectBar::empty()
            .id("canvas-code-bar")
            .section_with(|g| {
                g.item(
                    ObjectBarItem::dropdown(
                        "code-language",
                        languages,
                        Some(SharedString::from(selected_lang)),
                    )
                    .icon("code")
                    .width(px(124.0))
                    .menu_width(px(210.0))
                    .max_menu_height(px(280.0))
                    .searchable(true)
                    .on_select({
                        let view = view.clone();
                        move |lang, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_code_block(cx, |code| {
                                    code.set_language(lang.as_ref());
                                });
                            });
                        }
                    }),
                )
                .item(
                    ObjectBarItem::icon_button("code-theme", code.theme.toggle_icon())
                        .tooltip(if matches!(code.theme, DocumentTheme::Dark) {
                            "Switch to Light theme"
                        } else {
                            "Switch to Dark theme"
                        })
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.edit_active_code_block(cx, CodeBlock::toggle_theme);
                                });
                            }
                        }),
                )
                .item(
                    ObjectBarItem::icon_button("code-copy", "copy")
                        .tooltip("Copy code")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| this.copy_active_document(cx));
                            }
                        }),
                )
            })
            .section([
                ObjectBarItem::number("code-font-size", code.font_size, 8.0..=72.0)
                    .integer()
                    .icon("text-size")
                    .tooltip("Font size")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_code_block(cx, |code| code.set_font_size(value));
                            });
                        }
                    }),
                ObjectBarItem::number("code-padding", code.padding, 0.0..=64.0)
                    .integer()
                    .icon("box-padding")
                    .tooltip("Padding")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_code_block(cx, |code| {
                                    code.padding = value.clamp(0.0, 64.0);
                                });
                            });
                        }
                    }),
                ObjectBarItem::number("code-radius", code.corner_radius, 0.0..=48.0)
                    .integer()
                    .icon("border-radius")
                    .tooltip("Border radius")
                    .on_change(move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_code_block(cx, |code| {
                                code.corner_radius = value.clamp(0.0, 48.0);
                            });
                        });
                    }),
            ])
            .theme(theme.clone())
            .density(density)
    }

    fn markdown_bar(
        &self,
        id: ObjectId,
        md: &Markdown,
        theme: &Theme,
        density: Density,
        cx: &mut Context<Self>,
    ) -> ObjectBar {
        let view = cx.entity();
        let editing_source = !md.preview
            || self.inline_edit.target == Some(crate::editor::EditTarget::MarkdownBody(id));
        let format_btn = |btn_id: &'static str,
                          icon: &'static str,
                          tooltip: &'static str,
                          format: MarkdownFormat| {
            ObjectBarItem::icon_button(btn_id, icon)
                .tooltip(tooltip)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.apply_markdown_format(format, cx));
                    }
                })
        };
        let _ = self.active_markdown_selection(id, cx);
        ObjectBar::empty()
            .id("canvas-markdown-bar")
            .section([
                ObjectBarItem::icon_button(
                    "md-preview",
                    if editing_source { "file-text" } else { "code" },
                )
                .selected(editing_source)
                .tooltip(if editing_source {
                    "Show Markdown preview"
                } else {
                    "Edit Markdown source"
                })
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_markdown(cx, Markdown::toggle_preview);
                        });
                    }
                }),
                ObjectBarItem::icon_button("md-theme", md.theme.toggle_icon())
                    .tooltip(if matches!(md.theme, DocumentTheme::Dark) {
                        "Switch to Light theme"
                    } else {
                        "Switch to Dark theme"
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_markdown(cx, Markdown::toggle_theme);
                            });
                        }
                    }),
                ObjectBarItem::icon_button("md-copy", "copy")
                    .tooltip("Copy Markdown")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| this.copy_active_document(cx));
                        }
                    }),
            ])
            .section([
                format_btn("md-heading", "h-2", "Heading", MarkdownFormat::Heading),
                format_btn("md-bold", "bold", "Bold", MarkdownFormat::Bold),
                format_btn("md-italic", "italic", "Italic", MarkdownFormat::Italic),
                format_btn(
                    "md-strike",
                    "strikethrough",
                    "Strikethrough",
                    MarkdownFormat::Strike,
                ),
                format_btn(
                    "md-bullet",
                    "list",
                    "Bullet list",
                    MarkdownFormat::BulletList,
                ),
                format_btn(
                    "md-number",
                    "list-numbers",
                    "Numbered list",
                    MarkdownFormat::NumberList,
                ),
                format_btn("md-quote", "blockquote", "Quote", MarkdownFormat::Quote),
                format_btn("md-link", "link", "Link", MarkdownFormat::Link),
            ])
            .section([
                ObjectBarItem::number("md-font-size", md.font_size, 8.0..=72.0)
                    .integer()
                    .icon("text-size")
                    .tooltip("Font size")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_markdown(cx, |md| md.set_font_size(value));
                            });
                        }
                    }),
                ObjectBarItem::number("md-padding", md.padding, 0.0..=64.0)
                    .integer()
                    .icon("box-padding")
                    .tooltip("Padding")
                    .on_change({
                        let view = view.clone();
                        move |value, _, cx| {
                            view.update(cx, |this, cx| {
                                this.edit_active_markdown(cx, |md| {
                                    md.padding = value.clamp(0.0, 64.0);
                                });
                            });
                        }
                    }),
                ObjectBarItem::number("md-radius", md.corner_radius, 0.0..=48.0)
                    .integer()
                    .icon("border-radius")
                    .tooltip("Border radius")
                    .on_change(move |value, _, cx| {
                        view.update(cx, |this, cx| {
                            this.edit_active_markdown(cx, |md| {
                                md.corner_radius = value.clamp(0.0, 48.0);
                            });
                        });
                    }),
            ])
            .theme(theme.clone())
            .density(density)
    }

    fn toolbar_paint(
        &self,
        id: &'static str,
        tooltip: &'static str,
        which: TextChrome,
        paint: &duckx_core::Paint,
        cx: &mut Context<Self>,
    ) -> ObjectBarColor {
        let view = cx.entity();
        let target = match which {
            TextChrome::PathFill => crate::editor::gradient_edit::GradientTarget::Fill,
            TextChrome::PathStroke => crate::editor::gradient_edit::GradientTarget::Stroke,
            _ => crate::editor::gradient_edit::GradientTarget::Fill,
        };
        let active_id = self.session.context().selection().active();
        let selected_index = self
            .gradient_edit
            .selected_stop
            .filter(|(id, t, _)| Some(*id) == active_id && *t == target)
            .map(|(_, _, idx)| idx);
        ObjectBarColor::fill(id, core_paint_to_ui_fill(paint))
            .allow_gradient(true)
            .allow_radial_gradient(true)
            .allow_extended_gradients(true)
            .selected_index(selected_index)
            .on_select_index({
                let view = view.clone();
                move |idx, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(obj_id) = this.session.context().selection().active() {
                            this.gradient_edit.set_target(target);
                            this.gradient_edit.selected_stop = Some((obj_id, target, idx));
                            cx.notify();
                        }
                    });
                }
            })
            .close_on_outside_click(!(paint.is_gradient() && self.session.selection().len() == 1))
            .outline(which == TextChrome::PathStroke)
            .tooltip(tooltip)
            .open(self.picker == Some(which))
            .custom_colors(self.themes.custom_palette_colors())
            .custom_gradients(self.themes.custom_palette_gradients())
            .on_add_color({
                let view = view.clone();
                move |color, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.add_palette_color(color) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_color({
                let view = view.clone();
                move |color, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.remove_palette_color(color) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_add_gradient({
                let view = view.clone();
                move |grad, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.add_palette_gradient(grad) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_gradient({
                let view = view.clone();
                move |grad, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.remove_palette_gradient(&grad) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_toggle_open({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.picker = if this.picker == Some(which) {
                            this.cancel_gradient_gesture();
                            this.gradient_edit.selected_stop = None;
                            None
                        } else {
                            this.stroke_dash_open = None;
                            this.text_bar.close_popovers();
                            this.styles.presets_open = false;
                            this.styles.preset_context_menu = None;
                            this.comic.layout_popover_open = false;
                            this.flow.close_popovers();
                            match which {
                                TextChrome::PathFill => this
                                    .gradient_edit
                                    .set_target(crate::editor::gradient_edit::GradientTarget::Fill),
                                TextChrome::PathStroke => this.gradient_edit.set_target(
                                    crate::editor::gradient_edit::GradientTarget::Stroke,
                                ),
                                _ => {}
                            }
                            Some(which)
                        };
                        cx.notify();
                    });
                }
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.picker == Some(which) {
                            this.cancel_gradient_gesture();
                            this.gradient_edit.selected_stop = None;
                            this.gradient_edit.note_picker_closed();
                            this.picker = None;
                            cx.notify();
                        }
                    });
                }
            })
            .on_fill_change(move |next, _, cx| {
                view.update(cx, |this, cx| match which {
                    TextChrome::PathFill => {
                        this.gradient_edit
                            .set_target(crate::editor::gradient_edit::GradientTarget::Fill);
                        this.edit_path_style(cx, |path| {
                            path.fill = Some(ui_fill_to_core_paint(&next, path.fill.as_ref()));
                        });
                    }
                    TextChrome::PathStroke => {
                        this.gradient_edit
                            .set_target(crate::editor::gradient_edit::GradientTarget::Stroke);
                        this.edit_path_style(cx, |path| {
                            path.stroke = ui_fill_to_core_paint(&next, Some(&path.stroke));
                            if path.stroke.is_visible() && path.stroke_width <= 0.001 {
                                path.stroke_width = 2.0;
                            }
                        });
                    }
                    _ => {}
                });
            })
    }

    fn toolbar_color(
        &self,
        id: &'static str,
        tooltip: &'static str,
        which: TextChrome,
        color: Rgba,
        cx: &mut Context<Self>,
    ) -> ObjectBarColor {
        let view = cx.entity();
        ObjectBarItem::color(id, ui_color(color))
            .outline(matches!(
                which,
                TextChrome::Stroke
                    | TextChrome::PathStroke
                    | TextChrome::DrawStroke
                    | TextChrome::DrawToolStroke
                    | TextChrome::LineStroke
                    | TextChrome::BookmarkStroke
                    | TextChrome::ComicStroke
                    | TextChrome::FrameStroke
                    | TextChrome::FlowStroke
                    | TextChrome::FlowToolStroke
            ))
            .tooltip(tooltip)
            .open(self.picker == Some(which))
            .custom_colors(self.themes.custom_palette_colors())
            .on_add_color({
                let view = view.clone();
                move |color, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.add_palette_color(color) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_remove_color({
                let view = view.clone();
                move |color, _, cx| {
                    view.update(cx, |this, cx| {
                        if this.themes.remove_palette_color(color) {
                            cx.notify();
                        }
                    });
                }
            })
            .on_toggle_open({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.picker = if this.picker == Some(which) {
                            this.cancel_gradient_gesture();
                            this.gradient_edit.selected_stop = None;
                            None
                        } else {
                            this.stroke_dash_open = None;
                            let keep_background =
                                matches!(which, TextChrome::Fill | TextChrome::Stroke)
                                    && this.text_bar.background_open;
                            if keep_background {
                                this.text_bar.close_character_popover();
                            } else {
                                this.text_bar.close_popovers();
                            }
                            this.styles.presets_open = false;
                            this.styles.preset_context_menu = None;
                            this.comic.layout_popover_open = false;
                            this.flow.close_popovers();
                            Some(which)
                        };
                        cx.notify();
                    });
                }
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.picker == Some(which) {
                            if matches!(which, TextChrome::Fill | TextChrome::Stroke) {
                                this.note_text_bar_child_closed();
                            }
                            this.gradient_edit.note_picker_closed();
                            this.picker = None;
                            cx.notify();
                        }
                    });
                }
            })
            .on_change(move |color, _, cx| {
                view.update(cx, |this, cx| match which {
                    TextChrome::Ink => {
                        let active_id = this.session.context().selection().active();
                        let range = active_id.and_then(|id| this.active_text_selection(id, cx));
                        let rgba = core_rgba(color);
                        this.edit_active_text(cx, |text| {
                            if let Some(range) = range.clone() {
                                text.set_range_color(range, rgba);
                            } else {
                                text.set_all_color(rgba);
                            }
                        });
                    }
                    TextChrome::Fill => {
                        this.edit_active_text(cx, |text| text.fill = core_rgba(color))
                    }
                    TextChrome::Stroke => this.edit_active_text(cx, |text| {
                        text.stroke = core_rgba(color);
                        if text.stroke.a > 0.001 && text.stroke_width <= 0.001 {
                            text.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::PathFill => {
                        this.edit_path_style(cx, |path| {
                            path.fill = Some(duckx_core::Paint::Solid(core_rgba(color)))
                        })
                    }
                    TextChrome::PathStroke => this.edit_path_style(cx, |path| {
                        let next = core_rgba(color);
                        path.stroke = duckx_core::Paint::Solid(next);
                        if next.a > 0.001 && path.stroke_width <= 0.001 {
                            path.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::DrawStroke => this.edit_draw_style(cx, |draw| {
                        let next = core_rgba(color);
                        draw.set_stroke_color(next);
                        if next.a > 0.001 && draw.default_width <= 0.001 {
                            draw.adjust_stroke_width(2.0);
                        }
                    }),
                    TextChrome::DrawToolStroke => this.edit_draw_tool_recent_style(cx, |d| {
                        d.stroke = core_rgba(color);
                        if d.stroke.a > 0.001 && d.stroke_width <= 0.001 {
                            d.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::LineStroke => this.edit_line_style(cx, |line| {
                        line.stroke = core_rgba(color);
                        if line.stroke.a > 0.001 && line.stroke_width <= 0.001 {
                            line.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::FlowStroke => this.edit_selected_flow(cx, |flow, _| {
                        flow.stroke = core_rgba(color);
                        if flow.stroke.a > 0.001 && flow.stroke_width <= 0.001 {
                            flow.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::FlowToolStroke => this.edit_flow_tool_recent_style(cx, |f| {
                        f.stroke = core_rgba(color);
                        if f.stroke.a > 0.001 && f.stroke_width <= 0.001 {
                            f.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::BookmarkInk => {
                        this.edit_active_bookmark(cx, |bm| bm.text_color = core_rgba(color))
                    }
                    TextChrome::BookmarkFill => {
                        this.edit_active_bookmark(cx, |bm| bm.fill = core_rgba(color))
                    }
                    TextChrome::BookmarkStroke => {
                        this.edit_active_bookmark(cx, |bm| bm.stroke = core_rgba(color))
                    }
                    TextChrome::PaletteSwatch => {
                        let rgba = core_rgba(color);
                        if let Some(id) = (this.session.selection().len() == 1)
                            .then(|| this.session.selection().iter().next())
                            .flatten()
                        {
                            let target_sid = this
                                .color_palette_ui
                                .active_swatch
                                .and_then(|(oid, sid)| (oid == id).then_some(sid));
                            this.edit_active_color_palette(cx, true, |pal| {
                                let sid = target_sid.or_else(|| pal.swatches.first().map(|s| s.id));
                                if let Some(sid) = sid {
                                    pal.update_swatch(sid, None, Some(rgba))
                                } else {
                                    false
                                }
                            });
                        }
                    }
                    TextChrome::ComicFill => {
                        let rgba = core_rgba(color);
                        if this.is_comic_edit_mode()
                            && let Some(leaf_id) = this.comic.selected_leaf
                        {
                            this.edit_active_comic_grid(false, cx, |grid| {
                                if grid.has_leaf(leaf_id) {
                                    grid.set_leaf_fill(leaf_id, Some(rgba));
                                } else {
                                    grid.fill = rgba;
                                    grid.clear_leaf_fills();
                                }
                            });
                        } else {
                            this.edit_selected_comic_grids(false, cx, |grid| {
                                grid.fill = rgba;
                                grid.clear_leaf_fills();
                            });
                        }
                    }
                    TextChrome::ComicStroke => this.edit_selected_comic_grids(false, cx, |grid| {
                        grid.stroke = core_rgba(color);
                        if grid.stroke.a > 0.001 && grid.border_width <= 0.001 {
                            grid.border_width = 2.0;
                        }
                    }),
                    TextChrome::FrameFill => {
                        this.edit_active_frame(cx, |frame| frame.fill = core_rgba(color))
                    }
                    TextChrome::FrameStroke => this.edit_active_frame(cx, |frame| {
                        frame.stroke = core_rgba(color);
                        if frame.stroke.a > 0.001 && frame.stroke_width <= 0.001 {
                            frame.stroke_width = 2.0;
                        }
                    }),
                    TextChrome::SvgColor => this.edit_active_svg(true, cx, |svg| {
                        svg.color = core_rgba(color);
                        svg.preserve_colors = false;
                    }),
                });
            })
    }

    fn style_presets_item(
        &self,
        active_family: StylePresetFamily,
        cx: &mut Context<Self>,
    ) -> ObjectBarPopover {
        let view = cx.entity();
        let matching_presets: Vec<StylePreset> = self
            .styles
            .presets
            .items
            .iter()
            .filter(|preset| preset.payload.family() == active_family)
            .cloned()
            .collect();
        let scroll_handle = self.styles.presets_scroll.clone();
        let context_menu_open = self.styles.preset_context_menu.is_some();

        ObjectBarItem::popover("style-presets", "palette")
            .selected(self.styles.presets_open)
            .tooltip("Style Presets")
            .tooltip_description("Save the current style, or click a swatch to apply it")
            .open(self.styles.presets_open)
            .placement(PopoverPlacement::BottomLeft)
            .dismiss_on_outside_click(!context_menu_open)
            .frame(Frame::medium().row().align_center())
            .on_click({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.styles.presets_open = !this.styles.presets_open;
                        if this.styles.presets_open {
                            this.picker = None;
                            this.stroke_dash_open = None;
                            this.text_bar.close_popovers();
                            this.flow.close_popovers();
                        }
                        this.styles.preset_context_menu = None;
                        cx.notify();
                    });
                }
            })
            .on_close({
                let view = view.clone();
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        if this.styles.preset_context_menu.is_some() {
                            return;
                        }
                        if this.styles.presets_open {
                            this.styles.presets_open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .content(move |theme, density| {
                let save_btn = Button::icon_square("plus")
                    .id("style-preset-save")
                    .width(px(STYLE_PRESET_SWATCH_SIZE))
                    .height(px(STYLE_PRESET_SWATCH_SIZE))
                    .tooltip("Save style preset")
                    .on_click({
                        let view = view.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.styles.preset_context_menu = None;
                                this.save_style_preset_from_selected(cx);
                                cx.notify();
                            });
                        }
                    })
                    .theme(theme.clone())
                    .density(density);

                let divider = Divider::vertical().length(px(28.0)).theme(theme.clone());

                let body_right: AnyElement = if matching_presets.is_empty() {
                    div()
                        .px(px(density.sizes().inset_x_compact))
                        .child(
                            UiText::new("No saved styles yet")
                                .xs()
                                .secondary()
                                .nowrap()
                                .theme(theme.clone()),
                        )
                        .into_any_element()
                } else {
                    let gap = theme.frame.gap(FrameTier::Medium);
                    let edge_opacity = gpui_duckx::ScrollEdgeOpacity::horizontal(
                        &scroll_handle,
                        theme,
                        gpui_duckx::SurfaceKind::Floating,
                    );
                    let swatches: Vec<AnyElement> = matching_presets
                        .iter()
                        .enumerate()
                        .map(|(ix, preset)| {
                            let op = edge_opacity.item_opacity(&scroll_handle, ix);
                            let el = style_preset_swatch(preset, theme, &view);
                            if op < 0.999 {
                                div().flex_shrink_0().opacity(op).child(el).into_any_element()
                            } else {
                                el
                            }
                        })
                        .collect();
                    let max_strip_w = px(
                        STYLE_PRESET_VISIBLE_SWATCHES * (STYLE_PRESET_SWATCH_SIZE + gap)
                    );
                    div()
                        .relative()
                        .max_w(max_strip_w)
                        .overflow_hidden()
                        .child(
                            div()
                                .id("style-presets-scroll")
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(gap))
                                .overflow_x_scroll()
                                .track_scroll(&scroll_handle)
                                .on_scroll(|_, window, cx| {
                                    cx.stop_propagation();
                                    window.refresh();
                                })
                                .children(swatches),
                        )
                        .child(
                            gpui_duckx::ScrollEdgeFade::horizontal(&scroll_handle)
                                .surface(gpui_duckx::SurfaceKind::Floating)
                                .theme(theme.clone())
                                .density(density),
                        )
                        .into_any_element()
                };

                div()
                    .id("style-presets-popover-body")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(theme.frame.gap(FrameTier::Medium)))
                    .on_mouse_down(MouseButton::Left, {
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                if this.styles.preset_context_menu.take().is_some() {
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .child(save_btn)
                    .child(divider)
                    .child(body_right)
                    .into_any_element()
            })
    }
}

fn style_preset_swatch(
    preset: &StylePreset,
    theme: &Theme,
    view: &gpui::Entity<Editor>,
) -> AnyElement {
    let look = preset_swatch_look(&preset.payload);
    let swatch_radius = px(look.radius.min(STYLE_PRESET_SWATCH_SIZE * 0.5));
    let hover_pad = px(STYLE_PRESET_SWATCH_HOVER_PADDING);
    let ring_color = to_hsla(theme.button_hover_bg());
    let text_lg = px(theme.typography.size(TextSize::Lg));
    let apply_id = preset.id.clone();
    let delete_id = preset.id.clone();

    div()
        .id(SharedString::from(format!(
            "style-preset-cell-{}",
            preset.id
        )))
        .flex_shrink_0()
        .p(hover_pad)
        .rounded(swatch_radius + hover_pad)
        .border_2()
        .border_color(to_hsla(Color::TRANSPARENT))
        .hover(move |s| s.border_color(ring_color))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, {
            let view = view.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                let id = apply_id.clone();
                view.update(cx, |this, cx| {
                    this.styles.preset_context_menu = None;
                    this.apply_style_preset_to_selected(&id, cx);
                });
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let view = view.clone();
            move |event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let id = delete_id.clone();
                let position = event.position;
                view.update(cx, |this, cx| {
                    this.styles.preset_context_menu = Some(StylePresetContextMenu {
                        preset_id: id,
                        position,
                    });
                    cx.notify();
                });
            }
        })
        .child(
            if look.fill.is_gradient() {
                div()
                    .relative()
                    .size(px(STYLE_PRESET_SWATCH_SIZE))
                    .rounded(swatch_radius)
                    .overflow_hidden()
                    .child(
                        FillPreview::new(core_paint_to_ui_fill(&look.fill))
                            .radius(swatch_radius)
                            .checkerboard(true)
                            .bordered(false)
                            .fill_size()
                            .theme(theme.clone()),
                    )
                    .when(look.border_width > 0.0, |d| {
                        d.border(px(look.border_width))
                            .border_color(to_hsla(ui_color(look.stroke.representative_rgba())))
                    })
                    .into_any_element()
            } else {
                div()
                    .size(px(STYLE_PRESET_SWATCH_SIZE))
                    .rounded(swatch_radius)
                    .bg(to_hsla(ui_color(look.fill.representative_rgba())))
                    .border(px(look.border_width))
                    .border_color(to_hsla(ui_color(look.stroke.representative_rgba())))
                    .when_some(look.text_color, |d, color| {
                        d.flex().items_center().justify_center().child(
                            div()
                                .text_size(text_lg)
                                .font_weight(FontWeight::BOLD)
                                .text_color(to_hsla(ui_color(color)))
                                .child("Aa"),
                        )
                    })
                    .into_any_element()
            },
        )
        .into_any_element()
}

pub(crate) fn core_paint_to_ui_fill(paint: &duckx_core::Paint) -> ColorFill {
    match paint {
        duckx_core::Paint::Solid(c) => ColorFill::Solid(ui_color(*c)),
        duckx_core::Paint::Linear(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| UiGradientStop::new(s.offset, ui_color(s.color)))
                .collect();
            ColorFill::LinearGradient(UiLinearGradient::new(g.angle_degrees(), stops))
        }
        duckx_core::Paint::Radial(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| UiGradientStop::new(s.offset, ui_color(s.color)))
                .collect();
            let spread = match g.spread {
                duckx_core::GradientSpread::Pad => UiGradientSpread::Pad,
                duckx_core::GradientSpread::Reflect => UiGradientSpread::Reflect,
                duckx_core::GradientSpread::Repeat => UiGradientSpread::Repeat,
            };
            ColorFill::RadialGradient(
                UiRadialGradient::new([g.center.x, g.center.y], g.radius, stops)
                    .with_spread(spread),
            )
        }
        duckx_core::Paint::Conic(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| UiGradientStop::new(s.offset, ui_color(s.color)))
                .collect();
            let spread = match g.spread {
                duckx_core::GradientSpread::Pad => UiGradientSpread::Pad,
                duckx_core::GradientSpread::Reflect => UiGradientSpread::Reflect,
                duckx_core::GradientSpread::Repeat => UiGradientSpread::Repeat,
            };
            let mut conic = UiConicGradient::new([g.center.x, g.center.y], g.angle, stops);
            conic.spread = spread;
            ColorFill::ConicGradient(conic)
        }
        duckx_core::Paint::Diamond(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| UiGradientStop::new(s.offset, ui_color(s.color)))
                .collect();
            let spread = match g.spread {
                duckx_core::GradientSpread::Pad => UiGradientSpread::Pad,
                duckx_core::GradientSpread::Reflect => UiGradientSpread::Reflect,
                duckx_core::GradientSpread::Repeat => UiGradientSpread::Repeat,
            };
            let mut dia =
                UiDiamondGradient::new([g.center.x, g.center.y], g.radius, g.angle, stops);
            dia.spread = spread;
            ColorFill::DiamondGradient(dia)
        }
        duckx_core::Paint::Freeform(g) => {
            let points = g
                .points
                .iter()
                .map(|p| {
                    UiFreeformPoint::new([p.pos.x, p.pos.y], ui_color(p.color))
                        .with_spread(p.spread)
                })
                .collect();
            ColorFill::FreeformGradient(UiFreeformGradient::new(points).with_falloff(g.falloff))
        }
    }
}

/// Picker angles are treated as unchanged within this many degrees, including 0/360 wrap.
const LINEAR_ANGLE_EPSILON_DEG: f32 = 0.05;

fn normalize_linear_angle_deg(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let wrapped = angle.rem_euclid(360.0);
    if wrapped >= 360.0 || wrapped.abs() < 1e-5 {
        0.0
    } else {
        wrapped
    }
}

fn linear_angles_match(a: f32, b: f32) -> bool {
    let diff = (normalize_linear_angle_deg(a) - normalize_linear_angle_deg(b)).abs();
    diff.min(360.0 - diff) <= LINEAR_ANGLE_EPSILON_DEG
}

/// Reorients `start`/`end` around their midpoint so the axis matches `angle_deg`,
/// keeping the handle span. CSS convention: `0°` bottom→top, `90°` left→right.
fn reorient_linear_handles(
    start: duckx_core::Vec2,
    end: duckx_core::Vec2,
    angle_deg: f32,
) -> (duckx_core::Vec2, duckx_core::Vec2) {
    let mid = duckx_core::Vec2::new((start.x + end.x) * 0.5, (start.y + end.y) * 0.5);
    let span = (end.x - start.x).hypot(end.y - start.y);
    if !span.is_finite() || span < 1e-6 {
        return (start, end);
    }
    let rad = normalize_linear_angle_deg(angle_deg).to_radians();
    let dir_x = rad.sin();
    let dir_y = -rad.cos();
    let half = span * 0.5;
    (
        duckx_core::Vec2::new(mid.x - dir_x * half, mid.y - dir_y * half),
        duckx_core::Vec2::new(mid.x + dir_x * half, mid.y + dir_y * half),
    )
}

pub(crate) fn ui_fill_to_core_paint(
    fill: &ColorFill,
    prev: Option<&duckx_core::Paint>,
) -> duckx_core::Paint {
    match fill {
        ColorFill::Solid(c) => duckx_core::Paint::Solid(core_rgba(*c)),
        ColorFill::LinearGradient(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| duckx_core::GradientStop::new(s.position, core_rgba(s.color)))
                .collect();
            let next = if let Some(prev_lin) = prev.and_then(duckx_core::Paint::as_linear) {
                let (start, end) = if linear_angles_match(g.angle, prev_lin.angle_degrees()) {
                    (prev_lin.start, prev_lin.end)
                } else {
                    reorient_linear_handles(prev_lin.start, prev_lin.end, g.angle)
                };
                duckx_core::LinearGradient {
                    start,
                    end,
                    stops,
                    spread: prev_lin.spread,
                    transform: prev_lin.transform,
                }
            } else {
                duckx_core::LinearGradient::from_angle(g.angle, stops)
            };
            duckx_core::Paint::Linear(next.sanitized())
        }
        ColorFill::RadialGradient(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| duckx_core::GradientStop::new(s.position, core_rgba(s.color)))
                .collect();
            let center = duckx_core::Vec2::new(g.center[0], g.center[1]);
            let (focal, focal_radius) = if let Some(prev_rad) = prev.and_then(duckx_core::Paint::as_radial) {
                let dfx = prev_rad.focal.x - prev_rad.center.x;
                let dfy = prev_rad.focal.y - prev_rad.center.y;
                (
                    duckx_core::Vec2::new(center.x + dfx, center.y + dfy),
                    prev_rad.focal_radius,
                )
            } else {
                (center, 0.0)
            };
            let spread = match g.spread {
                UiGradientSpread::Pad => duckx_core::GradientSpread::Pad,
                UiGradientSpread::Reflect => duckx_core::GradientSpread::Reflect,
                UiGradientSpread::Repeat => duckx_core::GradientSpread::Repeat,
            };
            duckx_core::Paint::Radial(
                duckx_core::RadialGradient {
                    center,
                    radius: g.radius,
                    focal,
                    focal_radius,
                    stops,
                    spread,
                    transform: prev
                        .and_then(duckx_core::Paint::as_radial)
                        .and_then(|p| p.transform),
                }
                .sanitized(),
            )
        }
        ColorFill::ConicGradient(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| duckx_core::GradientStop::new(s.position, core_rgba(s.color)))
                .collect();
            let spread = match g.spread {
                UiGradientSpread::Pad => duckx_core::GradientSpread::Pad,
                UiGradientSpread::Reflect => duckx_core::GradientSpread::Reflect,
                UiGradientSpread::Repeat => duckx_core::GradientSpread::Repeat,
            };
            duckx_core::Paint::Conic(
                duckx_core::ConicGradient {
                    center: duckx_core::Vec2::new(g.center[0], g.center[1]),
                    angle: g.angle,
                    stops,
                    spread,
                    transform: prev
                        .and_then(duckx_core::Paint::as_conic)
                        .and_then(|p| p.transform),
                }
                .sanitized(),
            )
        }
        ColorFill::DiamondGradient(g) => {
            let stops = g
                .stops
                .iter()
                .map(|s| duckx_core::GradientStop::new(s.position, core_rgba(s.color)))
                .collect();
            let spread = match g.spread {
                UiGradientSpread::Pad => duckx_core::GradientSpread::Pad,
                UiGradientSpread::Reflect => duckx_core::GradientSpread::Reflect,
                UiGradientSpread::Repeat => duckx_core::GradientSpread::Repeat,
            };
            duckx_core::Paint::Diamond(
                duckx_core::DiamondGradient {
                    center: duckx_core::Vec2::new(g.center[0], g.center[1]),
                    radius: g.radius,
                    angle: g.angle,
                    stops,
                    spread,
                    transform: prev
                        .and_then(duckx_core::Paint::as_diamond)
                        .and_then(|p| p.transform),
                }
                .sanitized(),
            )
        }
        ColorFill::FreeformGradient(g) => {
            let points = g
                .points
                .iter()
                .map(|p| {
                    duckx_core::FreeformPoint::new(
                        duckx_core::Vec2::new(p.pos[0], p.pos[1]),
                        core_rgba(p.color),
                    )
                    .with_spread(p.spread)
                })
                .collect();
            duckx_core::Paint::Freeform(
                duckx_core::FreeformGradient {
                    points,
                    falloff: g.falloff,
                    transform: prev
                        .and_then(duckx_core::Paint::as_freeform)
                        .and_then(|p| p.transform),
                }
                .sanitized(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckx_core::{GradientSpread, LinearGradient, Paint, Rgba, Vec2};

    fn red() -> Rgba {
        Rgba::new(1.0, 0.0, 0.0, 1.0)
    }

    fn blue() -> Rgba {
        Rgba::new(0.0, 0.0, 1.0, 1.0)
    }

    fn green() -> Rgba {
        Rgba::new(0.0, 1.0, 0.0, 1.0)
    }

    fn ui_stops(stops: &[(f32, Rgba)]) -> Vec<UiGradientStop> {
        stops
            .iter()
            .map(|(offset, color)| UiGradientStop::new(*offset, ui_color(*color)))
            .collect()
    }

    fn linear_fill(angle: f32, stops: &[(f32, Rgba)]) -> ColorFill {
        ColorFill::LinearGradient(UiLinearGradient::new(angle, ui_stops(stops)))
    }

    fn partial_linear() -> LinearGradient {
        LinearGradient {
            start: Vec2::new(0.2, 0.35),
            end: Vec2::new(0.7, 0.55),
            stops: vec![
                duckx_core::GradientStop::new(0.0, red()),
                duckx_core::GradientStop::new(1.0, blue()),
            ],
            spread: GradientSpread::Reflect,
            transform: Some([1.1, 0.05, -0.02, 0.9, 0.03, -0.04]),
        }
    }

    fn handle_span(g: &LinearGradient) -> f32 {
        (g.end.x - g.start.x).hypot(g.end.y - g.start.y)
    }

    fn handle_mid(g: &LinearGradient) -> Vec2 {
        Vec2::new((g.start.x + g.end.x) * 0.5, (g.start.y + g.end.y) * 0.5)
    }

    fn angle_diff_deg(a: f32, b: f32) -> f32 {
        let diff = (a - b).abs();
        diff.min(360.0 - diff)
    }

    #[test]
    fn linear_color_only_update_preserves_non_default_handles() {
        let prev = Paint::Linear(partial_linear());
        let fill = linear_fill(
            prev.as_linear().unwrap().angle_degrees(),
            &[(0.0, green()), (0.45, red()), (1.0, blue())],
        );
        let Paint::Linear(next) = ui_fill_to_core_paint(&fill, Some(&prev)) else {
            panic!("expected linear");
        };
        let prev_lin = prev.as_linear().unwrap();
        assert!((next.start.x - prev_lin.start.x).abs() < 1e-5);
        assert!((next.start.y - prev_lin.start.y).abs() < 1e-5);
        assert!((next.end.x - prev_lin.end.x).abs() < 1e-5);
        assert!((next.end.y - prev_lin.end.y).abs() < 1e-5);
        assert_eq!(next.stops.len(), 3);
        assert_eq!(next.stops[0].color, green());
        assert!((next.stops[1].offset - 0.45).abs() < 1e-5);
        assert_eq!(next.stops[1].color, red());
        assert_eq!(next.stops[2].color, blue());
    }

    #[test]
    fn linear_update_preserves_transform_and_spread() {
        let prev = Paint::Linear(partial_linear());
        let prev_lin = prev.as_linear().unwrap();
        let fill = linear_fill(prev_lin.angle_degrees(), &[(0.0, green()), (1.0, blue())]);
        let Paint::Linear(next) = ui_fill_to_core_paint(&fill, Some(&prev)) else {
            panic!("expected linear");
        };
        assert_eq!(next.spread, GradientSpread::Reflect);
        assert_eq!(next.transform, prev_lin.transform);
    }

    #[test]
    fn linear_angle_change_reorients_keeping_span_and_midpoint() {
        let prev = Paint::Linear(partial_linear());
        let prev_lin = prev.as_linear().unwrap();
        let prev_span = handle_span(prev_lin);
        let prev_mid = handle_mid(prev_lin);
        let fill = linear_fill(135.0, &[(0.0, red()), (1.0, blue())]);
        let Paint::Linear(next) = ui_fill_to_core_paint(&fill, Some(&prev)) else {
            panic!("expected linear");
        };
        assert!(
            (handle_span(&next) - prev_span).abs() < 1e-4,
            "span changed"
        );
        let mid = handle_mid(&next);
        assert!((mid.x - prev_mid.x).abs() < 1e-4 && (mid.y - prev_mid.y).abs() < 1e-4);
        assert!(
            angle_diff_deg(next.angle_degrees(), 135.0) < 0.05,
            "got {}",
            next.angle_degrees()
        );
        assert_eq!(next.spread, GradientSpread::Reflect);
        assert_eq!(next.transform, prev_lin.transform);
        assert!(
            (next.start.x - prev_lin.start.x).abs() > 1e-3
                || (next.start.y - prev_lin.start.y).abs() > 1e-3,
            "handles should move when angle changes"
        );
    }

    #[test]
    fn near_equal_and_wrapped_angles_do_not_shift_handles() {
        let mut prev_lin = partial_linear();
        // Vertical bottom→top is 0°; wrap 360° and a tiny delta must keep handles.
        prev_lin.start = Vec2::new(0.4, 0.8);
        prev_lin.end = Vec2::new(0.4, 0.2);
        assert!(angle_diff_deg(prev_lin.angle_degrees(), 0.0) < 0.05);
        let prev = Paint::Linear(prev_lin.clone());

        for angle in [0.0_f32, 360.0, 0.02, 359.98] {
            let fill = linear_fill(angle, &[(0.0, green()), (1.0, blue())]);
            let Paint::Linear(next) = ui_fill_to_core_paint(&fill, Some(&prev)) else {
                panic!("expected linear");
            };
            assert!(
                (next.start.x - prev_lin.start.x).abs() < 1e-5
                    && (next.start.y - prev_lin.start.y).abs() < 1e-5
                    && (next.end.x - prev_lin.end.x).abs() < 1e-5
                    && (next.end.y - prev_lin.end.y).abs() < 1e-5,
                "angle {angle} shifted handles to {:?} -> {:?}",
                next.start,
                next.end
            );
        }
    }

    #[test]
    fn switching_from_solid_to_linear_uses_from_angle_span() {
        let prev = Paint::Solid(red());
        let fill = linear_fill(90.0, &[(0.0, red()), (1.0, blue())]);
        let Paint::Linear(next) = ui_fill_to_core_paint(&fill, Some(&prev)) else {
            panic!("expected linear");
        };
        let expected = LinearGradient::from_angle(
            90.0,
            vec![
                duckx_core::GradientStop::new(0.0, red()),
                duckx_core::GradientStop::new(1.0, blue()),
            ],
        );
        assert!((next.start.x - expected.start.x).abs() < 1e-4);
        assert!((next.start.y - expected.start.y).abs() < 1e-4);
        assert!((next.end.x - expected.end.x).abs() < 1e-4);
        assert!((next.end.y - expected.end.y).abs() < 1e-4);
        assert_eq!(next.transform, None);
        assert_eq!(next.spread, GradientSpread::Pad);
    }
}
