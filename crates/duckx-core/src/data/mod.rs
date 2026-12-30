//! Document data: objects, payloads, assets, and node sockets.

mod ascii_artboard;
mod ascii_convert;
mod ascii_scene;
mod asset;
mod bookmark;
mod bool_nodes;
mod color_palette;
mod color_ramp;
mod comic_grid;
mod copy_files;
mod document;
mod document_block;
mod flow;
mod frame;
mod graph;
mod group;
mod math_nodes;
mod node_group;
mod node_payload;
mod nodes;
mod noise;
mod object;
pub(crate) use object::new_object_key;
mod paint;
mod payload;
mod photo_nodes;
mod plugin_object;
mod scheduled_tasks;
mod spatial;
mod state;
mod text_nodes;
mod todo;

pub use ascii_artboard::{
    AsciiArtboard, AsciiBoxStyle, AsciiExportFormat, SHADE_RAMP, draw_arrow, draw_diamond,
    draw_ellipse, draw_filled_rect, draw_line, draw_line_styled, draw_rect, draw_table_sized,
    draw_table_template, draw_tree_template, erase, erase_stroke, flood_fill, pen_stamp,
    pen_stroke, pick, shade_stamp, shade_stroke, stamp_template, stamp_template_styled,
};
pub use ascii_convert::{
    ALL_ASCII_UI_STAMPS, AsciiBannerFont, AsciiCharsetKind, AsciiDither, AsciiImageOptions,
    AsciiUiStamp, apply_ascii_grid_to_board, compute_ascii_image_dims, decode_image_to_rgba,
    find_ascii_ui_stamp, image_bytes_to_ascii_grid, prepare_ascii_proxy_image, render_ascii_banner,
    rgba_image_to_ascii_grid, rgba_image_to_ascii_grid_cached, stamp_ascii_banner, stamp_ascii_ui,
};
pub use ascii_scene::{
    AsciiFill, AsciiGradientDirection, AsciiLayer, AsciiLayerKind, AsciiStroke, AsciiTextAlign,
    composite_layers,
};
pub use asset::{AssetStore, content_digest};
pub use bookmark::Bookmark;
pub use bool_nodes::{
    CompareDataType, CompareOp, CompareVecMode, DEFAULT_COMPARE_EPSILON, LogicOp,
    MAX_COMPARE_EPSILON, MIN_COMPARE_EPSILON, eval_compare_color, eval_compare_number,
    eval_compare_text, eval_compare_vec2, sanitize_compare_epsilon,
};
pub use color_palette::{ColorPalette, PaletteSwatch, PaletteSwatchSeed};
pub use color_ramp::{
    ColorRampColorMode, ColorRampHueInterpolation, ColorRampInterpolation, ColorRampParams,
    ColorRampStop, DEFAULT_COLOR_RAMP_FACTOR, MAX_COLOR_RAMP_STOPS, MIN_COLOR_RAMP_STOPS,
};
pub use comic_grid::{
    ALL_COMIC_LAYOUT_PRESETS, ComicEvalResult, ComicGrid, ComicLayoutPreset, ComicNode, ComicPoly,
    EvaluatedComicLeaf, EvaluatedComicSeam, clamp_content_offset, clip_poly_halfplane,
    inset_from_seam, inset_from_seam_right, inset_poly, line_to_cut_params, point_in_poly,
    poly_aabb, poly_area, poly_centroid, rect_poly, round_convex_poly, seam_line_for_panel,
    seam_segment_on_poly, split_poly_by_line,
};
pub use copy_files::{CopyFiles, CopyFilesMode, CopyFilesNodeStatus, CopyFilesSummaryStatus};
pub use document::{Document, DocumentError, MAX_RASTER_EDGE, raster_pixel_size};
pub use document_block::{
    CODE_LANGUAGES, CodeBlock, CodeLanguageInfo, DocumentTheme, Markdown, MarkdownFormat,
    code_extension_for_language, code_language_from_extension, code_language_from_filename,
    default_code_filename, default_markdown_filename, is_supported_code_filename,
    is_supported_code_path, normalize_code_language, sanitize_code_filename,
    sanitize_markdown_filename,
};
pub use flow::{
    Compass4, Compass8, FLOW_HIT_TOLERANCE, Flow, FlowAnchor, FlowAnchorMode, FlowDirection,
    FlowEnd, FlowEndpoint, FlowGeometry, FlowPointer, FlowSide, flow_target_corners,
    flow_target_edge_point, flow_target_ports, flow_target_uv,
};
pub use frame::{
    Frame, FrameSource, enclosing_frame, enclosing_frame as enclosing_container,
    expand_frame_members, flow_can_belong_to_container, frame_members,
    frame_members as container_members, frames_fully_containing, is_frame,
    is_frame as is_container, selection_move_ids,
};
pub type Container = Frame;
pub type ContainerSource = FrameSource;
pub use graph::{ScalarValue, WireSplice};
pub use group::{
    Group, can_clip_members, clip_content_ids, clip_mask_id, collect_group_tree,
    expand_group_members, expand_to_path_ids, group_ancestors, group_chain, group_members,
    group_tight_aabb, is_clip_group, is_descendant_of_group, is_group, is_in_group_subtree,
    is_vector_illustration_group, outermost_group, promote_in_scope, promote_to_outer_groups,
    resolve_in_scope, select_in_scope, union_tight_aabb,
};
pub use math_nodes::{
    ClampMode, MapRangeInterpolation, MathOp, VectorMathOp, VectorSpace, eval_clamp,
    eval_map_range,
};
pub use node_group::{
    edit_scope_chain, in_edit_scope, is_node_group, nearest_node_group_parent, node_group_members,
    outermost_node_group, shown_on_canvas,
};
pub(crate) use node_payload::sanitize_group_port_value_for_type;
pub use node_payload::{
    AiNodeParams, AiOutputMode, AxialFringe, BlankBackground, BlankGradient, BlankGradientAxis,
    BlankGradientStop, BlankUnit, BlendLayer, BlendMode, BokehShape, ChannelMode, CustomNodeData,
    CustomNodeParamDef, CustomParamKind, FilterMode, GroupPort, GroupPortNumberConfig,
    GroupPortValue, ImageInputSource, LensEffects, MAX_BLEND_LAYER_NAME_LEN, MAX_BLEND_LAYERS,
    MAX_CUSTOM_CHANNEL_NAME_LEN, MAX_CUSTOM_CHANNELS, NodeCategory, NodeGroupData,
    NodeKind, NodeParams, NodePayload, NodeSubcategory, OutputImageFormat, OutputSettings,
    PreviewResolution, PromptAttachment,
    RASTER_SCALE_DEFAULT, RASTER_SCALE_MAX, RASTER_SCALE_MIN, ResizeFilter, ResizeFit,
    TILE_COUNT_MAX, TILE_COUNT_MIN, TILE_MAX_EDGE, TileSizeMode, VectorXyMode,
    default_blend_layer_name, default_custom_channel_name, next_blend_layer_name,
    next_custom_channel_name, resolved_blend_layer_name, resolved_custom_channel_name,
    sanitize_raster_scale, tile_count_from_number, tile_output_size,
};
pub use nodes::{
    Connection, HandleTag, SocketDef, SocketDir, SocketKey, SocketType, handle_tags_compatible,
    input_accepts, node_socket_defs, socket_defs, socket_defs_compatible, types_compatible,
};
pub use noise::{
    NoiseColorMode, NoiseDimension, NoiseFractal, NoiseKind, NoiseMetric, NoiseParams,
    WorleyFeature,
};
pub use object::Object;
pub use paint::{
    ConicGradient, DEFAULT_FREEFORM_FALLOFF, DiamondGradient, FreeformGradient, FreeformPoint,
    GradientSpread, GradientStop, LinearGradient, MAX_FREEFORM_FALLOFF, MAX_FREEFORM_POINTS,
    MIN_FREEFORM_FALLOFF, MIN_FREEFORM_POINTS, Paint, RadialGradient,
};
pub use text_nodes::{
    DEFAULT_TEMPLATE_SLOTS, DEFAULT_TEXT_WRAP_WIDTH, ImageToTextParams, MAX_TEMPLATE_SLOTS,
    MAX_TEXT_DECIMALS, MAX_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_PADDING, MAX_TEXT_IMAGE_RADIUS,
    MAX_TEXT_IMAGE_SIZE, MAX_TEXT_PAD_WIDTH, MAX_TEXT_WRAP_WIDTH, MIN_TEXT_IMAGE_DIM,
    MIN_TEXT_IMAGE_SIZE, OcrNodeEngine, OcrNodeOutputMode, ParseTextTarget, SliceSplitMode,
    TextMatchOp, TextToImageParams, TextTransformOp, ToTextColorFormat, ToTextDataType,
    eval_join_text, eval_parse_bool, eval_parse_color, eval_parse_number, eval_replace_text,
    eval_slice_split, eval_template, eval_text_info, eval_text_match, eval_text_transform,
    eval_to_text_bool, eval_to_text_color, eval_to_text_number, eval_to_text_vec2,
    ascii_artboard_image_dims, ascii_grid_image_dims,
};
pub use payload::{
    AnimatedImage, DimensionAxes, Draw, DrawStroke, Image, Line, PathPoint, Payload, PipState,
    Placeholder, ResizeMode, Rgba, Svg, Text, TextAlign, TextRunStyle, TextSpan, VectorPath,
    normalize_open_url, sanitize_embedded_url,
};
pub use photo_nodes::{
    BlackAndWhiteParams, ColorBand, ColorBandAdjust, ColorCalibrationParams, ColorGradingParams,
    ColorMixerParams, ColorWheelAdjust, CropAspect, CropStraightenParams, CurveChannel,
    DenoiseParams, FilmGrainParams, GlowParams, GradingWheelView, LensCorrectionParams,
    LightParams, Lut3dParams, LutInterpolation, OffsetParams, OffsetWrapMode, PhotoMaskMode,
    PhotoMaskParams, PresenceParams, ScopeMode, ScopesParams, SharpenParams, ToneCurveParams,
    VignetteParams, WhiteBalanceParams, build_curve_lut, default_curve_points,
    evaluate_monotone_spline, is_identity_curve, sanitize_curve_points,
};
pub use plugin_object::PluginObject;
pub use scheduled_tasks::{
    ALL_TIME_GRANULARITIES, ScheduledBar, ScheduledTask, ScheduledTasks, TimeColumn,
    TimeColumnGroup, TimeGranularity, assign_bar_lanes, column_group_label, column_tick_label,
    compute_columns, current_local_timestamp, default_view_range, format_now_indicator_label,
    group_time_columns, row_lane_count, snap_timestamp, snap_to_nearest_boundary,
    timeline_x_to_timestamp, timestamp_to_timeline_x,
};
pub(crate) use state::ObjectState;
pub use todo::{TodoList, TodoTask, TodoTaskSeed};
