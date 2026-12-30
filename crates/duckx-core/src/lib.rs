//! Headless canvas engine for Duckx Canvas.
//!
//! No GPUI, window, or input-device dependency. UI crates dispatch operators
//! and read this data; they do not mutate a document directly.
//!
//! Slices land in `ROADMAP.md` Phase 2. This crate currently contains slices
//! 2.1 (generational ids), 2.2 (document, payloads, asset store), 2.3
//! (editing context and session), 2.4 (one-shot and modal operators), 2.5
//! (per-object undo/redo), 2.6 (spatial index), 2.7 (socket schema and
//! connections), 2.8 (`.duckx` package), and 2.9 (legacy v4 import).

pub mod bento;
pub mod clipboard;
pub mod command;
pub mod context;
pub mod data;
pub mod draw_ink;
pub mod events;
pub mod host;
pub mod id;
pub mod image_format;
pub mod io;
mod io_flow;
mod io_recover;
mod io_v2;
mod io_v3;
pub mod legacy;
pub mod live;
pub mod recovery;
pub mod lint;
pub mod math;
pub mod observe;
pub mod ops;
pub mod paths;
pub mod schema;
pub mod session;
pub mod share;

#[cfg(test)]
mod history_orders;
pub mod snap_source;
pub mod snap_targets;
pub mod spatial_view;
pub mod style;

pub use duckx_geom::snap::{Axis, SnapKind};
pub use duckx_geom::{
    AnchorKind, AnchorRef, FillRule, PathAnchor, PathData, Point as SnapPoint, Rect as SnapRect,
    StrokeAlign, StrokeCap, StrokeJoin, SubPath,
};
pub use snap_source::{ObjectSnapGeometry, extract_object_snap_geometry};
pub use snap_targets::{
    SNAP_TARGET_BUDGET, SnapAnchor, SnapConfig, SnapGuideOverlay, SnapLine, SnapQuery, SnapResult,
    SnapTargets,
};
pub use spatial_view::{
    ContainmentRelation, MapOptions, NeighborAxis, NeighborRelation, OcclusionKind,
    OcclusionRelation, SpatialOptions, SpatialReport, analyze_spatial, analyze_spatial_ids,
    render_ascii_map, render_ascii_map_ids,
};

pub use bento::{
    ALL_BENTO_PATTERNS, BentoItem, BentoPattern, BentoPlacement, DEFAULT_BENTO_GAP,
    bento_transform_for_box, compute_bento_layout, compute_bento_layout_with,
};
pub use clipboard::{
    ClipboardBundle, ClipboardConnection, ClipboardObject, inspect_clipboard_json,
};
pub use command::{
    AlignKindParam, AlignTargetParam, Command, CommandResult, CrossAlign, DistributeKindParam,
    FsPolicy, ParentChange, PathfinderOpParam, RelativePlacement, StackDirection, StackMoveParam,
    batch_aliases_to_json,
};
pub use context::{Context, EditorMode, Selection, ToolKind, Viewport};
pub use data::{
    ALL_ASCII_UI_STAMPS, ALL_COMIC_LAYOUT_PRESETS, ALL_TIME_GRANULARITIES, AnimatedImage,
    AsciiArtboard, AsciiBannerFont, AsciiBoxStyle, AsciiCharsetKind, AsciiDither,
    AsciiExportFormat, AsciiFill, AsciiGradientDirection, AsciiImageOptions, AsciiLayer,
    AsciiLayerKind, AsciiStroke,
    AsciiTextAlign, AsciiUiStamp, AssetStore, SHADE_RAMP,
    prepare_ascii_proxy_image, rgba_image_to_ascii_grid_cached,
    AxialFringe, BlankBackground, BlankGradient, BlankGradientAxis, BlankGradientStop, BlankUnit,
    BlendLayer, BlendMode, BokehShape, Bookmark, ChannelMode, CodeBlock, ColorPalette,
    ColorRampColorMode,
    ColorRampHueInterpolation, ColorRampInterpolation, ColorRampParams, ColorRampStop,
    ComicEvalResult, ComicGrid, ComicLayoutPreset, ComicNode, ComicPoly, CompareDataType,
    CompareOp, CompareVecMode, Compass4, Compass8,
    Connection, ConicGradient, CopyFiles, CopyFilesMode, CopyFilesNodeStatus, CopyFilesSummaryStatus,
    CustomNodeData, CustomNodeParamDef, CustomParamKind, DEFAULT_COLOR_RAMP_FACTOR,
    DEFAULT_COMPARE_EPSILON, DEFAULT_TEMPLATE_SLOTS, DEFAULT_TEXT_WRAP_WIDTH, DiamondGradient,
    DimensionAxes,
    Document, DocumentError, DocumentTheme, Draw, DrawStroke, EvaluatedComicLeaf,
    EvaluatedComicSeam, FLOW_HIT_TOLERANCE, FilterMode, Flow, FlowAnchor, FlowAnchorMode,
    FlowDirection, FlowEnd,
    FlowEndpoint, FlowGeometry, FlowPointer, FlowSide, Frame, FrameSource, FreeformGradient,
    FreeformPoint, GradientSpread,
    GradientStop, Group, GroupPort,
    GroupPortNumberConfig, GroupPortValue, HandleTag, Image, ImageInputSource, ImageToTextParams,
    LensEffects, Line,
    DEFAULT_FREEFORM_FALLOFF,
    LinearGradient, LogicOp,
    MAX_BLEND_LAYER_NAME_LEN, MAX_BLEND_LAYERS, MAX_COLOR_RAMP_STOPS, MAX_COMPARE_EPSILON,
    MAX_CUSTOM_CHANNEL_NAME_LEN, MAX_CUSTOM_CHANNELS, MAX_FREEFORM_FALLOFF, MAX_FREEFORM_POINTS,
    MAX_TEMPLATE_SLOTS, MAX_TEXT_DECIMALS, MAX_TEXT_IMAGE_DIM, MAX_TEXT_IMAGE_PADDING,
    MAX_TEXT_IMAGE_RADIUS, MAX_TEXT_IMAGE_SIZE, MAX_TEXT_PAD_WIDTH, MAX_TEXT_WRAP_WIDTH,
    MIN_TEXT_IMAGE_DIM, MIN_TEXT_IMAGE_SIZE,
    Container, ContainerSource,
    MAX_RASTER_EDGE,
    MIN_COLOR_RAMP_STOPS, MIN_COMPARE_EPSILON, MIN_FREEFORM_FALLOFF, MIN_FREEFORM_POINTS,
    MapRangeInterpolation, Markdown,
    MarkdownFormat, MathOp,
    AiNodeParams, AiOutputMode, NodeCategory, ClampMode, PromptAttachment,
    NodeGroupData, NodeKind, NodeParams, NodePayload, NodeSubcategory, NoiseColorMode,
    NoiseDimension, NoiseFractal,
    NoiseKind, NoiseMetric, NoiseParams, Object, OcrNodeEngine, OcrNodeOutputMode,
    OutputImageFormat, OutputSettings, Paint,
    ParseTextTarget, PathPoint, Payload, PipState, PreviewResolution, RASTER_SCALE_DEFAULT,
    RASTER_SCALE_MAX,
    RASTER_SCALE_MIN, RadialGradient,
    BlackAndWhiteParams, ColorBand, ColorBandAdjust, ColorCalibrationParams, ColorGradingParams,
    ColorMixerParams, ColorWheelAdjust, CropAspect, CropStraightenParams, CurveChannel,
    DenoiseParams, FilmGrainParams, GlowParams, GradingWheelView, LensCorrectionParams,
    LightParams, Lut3dParams, LutInterpolation, OffsetParams, OffsetWrapMode, PhotoMaskMode,
    PhotoMaskParams, PresenceParams, ScopeMode, ScopesParams, SharpenParams, ToneCurveParams,
    VignetteParams, WhiteBalanceParams, build_curve_lut, default_curve_points,
    evaluate_monotone_spline, is_identity_curve, sanitize_curve_points,
    PluginObject,
    ResizeFilter, ResizeFit, ResizeMode, Rgba, ScalarValue, ScheduledBar, ScheduledTask,
    ScheduledTasks, SliceSplitMode, SocketDef, SocketDir, SocketKey, SocketType, Svg,
    TILE_COUNT_MAX, TILE_COUNT_MIN, TILE_MAX_EDGE, Text, TextAlign, TextMatchOp, TextRunStyle,
    TextSpan, TextToImageParams, TextTransformOp, TileSizeMode, TimeColumn, TimeColumnGroup,
    TimeGranularity,
    ToTextColorFormat, ToTextDataType, TodoList, TodoTask, TodoTaskSeed, VectorMathOp,
    VectorPath, VectorSpace, VectorXyMode, WireSplice, assign_bar_lanes, can_clip_members,
    clamp_content_offset, clip_content_ids, clip_mask_id, clip_poly_halfplane,
    code_extension_for_language, code_language_from_extension, code_language_from_filename,
    CODE_LANGUAGES, CodeLanguageInfo, is_supported_code_filename, is_supported_code_path,
    normalize_code_language,
    column_group_label, column_tick_label, compute_columns, content_digest,
    current_local_timestamp, default_blend_layer_name, default_code_filename,
    default_custom_channel_name, default_markdown_filename, default_view_range,
    apply_ascii_grid_to_board, compute_ascii_image_dims, decode_image_to_rgba,
    draw_arrow, draw_diamond, draw_ellipse, draw_filled_rect, draw_line, draw_line_styled,
    draw_rect, draw_table_sized, draw_table_template, draw_tree_template, find_ascii_ui_stamp,
    image_bytes_to_ascii_grid, render_ascii_banner, rgba_image_to_ascii_grid, shade_stamp,
    shade_stroke, stamp_ascii_banner, stamp_ascii_ui,
    edit_scope_chain, erase, erase_stroke, eval_clamp, eval_compare_color, eval_compare_number,
    eval_compare_text, eval_compare_vec2, eval_join_text, eval_map_range, eval_parse_bool,
    eval_parse_color, eval_parse_number, eval_replace_text, eval_slice_split, eval_template,
    eval_text_info, eval_text_match, eval_text_transform, eval_to_text_bool, eval_to_text_color,
    eval_to_text_number, eval_to_text_vec2, ascii_artboard_image_dims, ascii_grid_image_dims, enclosing_container, enclosing_frame,
    expand_frame_members, expand_group_members,
    expand_to_path_ids, flood_fill, flow_can_belong_to_container, flow_target_corners,
    flow_target_edge_point, flow_target_ports,
    flow_target_uv, format_now_indicator_label, container_members, frame_members,
    frames_fully_containing,
    group_ancestors, group_chain, group_members, group_tight_aabb, group_time_columns,
    handle_tags_compatible,
    in_edit_scope, input_accepts, inset_from_seam, inset_from_seam_right, inset_poly,
    is_clip_group, is_container, is_descendant_of_group, is_frame, is_group,
    is_in_group_subtree, is_node_group,
    line_to_cut_params, nearest_node_group_parent, next_blend_layer_name, next_custom_channel_name,
    node_group_members, node_socket_defs, normalize_open_url, outermost_group,
    outermost_node_group, pen_stamp, pen_stroke, pick, point_in_poly, poly_aabb, poly_area,
    poly_centroid, promote_in_scope, promote_to_outer_groups, raster_pixel_size, rect_poly,
    resolve_in_scope, resolved_blend_layer_name, resolved_custom_channel_name, round_convex_poly,
    row_lane_count, sanitize_code_filename, sanitize_compare_epsilon, sanitize_embedded_url,
    sanitize_markdown_filename,
    seam_line_for_panel, seam_segment_on_poly, select_in_scope, shown_on_canvas, snap_timestamp,
    snap_to_nearest_boundary, socket_defs, socket_defs_compatible, stamp_template, stamp_template_styled,
    timeline_x_to_timestamp, timestamp_to_timeline_x, tile_count_from_number, tile_output_size,
    types_compatible, union_tight_aabb,
    WorleyFeature,
};
pub use events::{SessionEvent, SessionEventDto};
pub use host::{ClipboardEffects, PlatformHost, TextMeasurer};
pub use id::{Arena, AssetId, ConnectionId, GenerationalId, LinkId, ObjectId, PayloadId};
pub use image_format::{
    SUPPORTED_IMAGE_EXTENSIONS, detect_image_asset_extension, image_dimensions_from_bytes,
    is_animated_gif_bytes, is_animated_image_bytes, is_animated_webp_bytes, is_apng_bytes,
    is_cineon_bytes, is_dds_bytes, is_dpx_bytes, is_exr_bytes, is_pfm_bytes, is_psd_bytes,
    is_sgi_bytes, is_supported_image_extension, is_supported_image_path, is_tga_bytes,
    is_tiff_bytes, parse_pfm_header,
};
pub use io::{
    DocumentMeta, DuckxSaveSnapshot, IoError, LegacyReport, LoadedPackage, LoadedView,
    PackageOrigin, SaveOptions, SavedView, load_duckx, load_duckx_package, load_duckx_path,
    save_duckx, save_duckx_package, save_duckx_to_path,
};
pub use recovery::{
    RecoveryIssue, RecoveryReport, UnreferencedAsset, asset_bytes_decodable, is_safe_zip_path,
};
pub use io_flow::{flow_from_json, flow_json_merge_patch, flow_to_json};
pub use legacy::{LegacyImport, SkipReason, SkippedObject, load_legacy_v4};
pub use lint::{LintCode, LintFinding, LintOptions, LintReport, LintSeverity, lint_document};
pub use live::{format_viewport_text, inspect_viewport_json};
pub use math::{Aabb, Affine2, Transform2D, Vec2};
pub use observe::{
    CanvasDelta, CanvasSnapshot, ObjectDelta, ObjectObservation, ObserveOptions, diff_snapshots,
    format_live_context_text, format_object_line, observe_delta_text, observe_document_text,
    observe_ids_text, observe_subtree_text,
};
pub use ops::{
    ActiveScaleSnap, AddFlow, AddObject, AddObjectsBatch, AlignKind, AlignObjectIds, AlignObjects, AlignPathPoints,
    AlignTarget, ApplyPayloads, ApplyTransforms, AssignComicPanelImages, Cardinal, CommittedEdit,
    ConnectSockets, ConvertSvgToPaths, ConvertTextToPaths, CopyFilesRuntimePatch, DeleteObjectIds,
    DeleteObjects, DeletePathPoints, DeletePathPointsResult, DeletePointsOutcome,
    DisconnectSockets, DissolveReroute, DistributeKind, DistributeObjectIds, DistributeObjects,
    DistributePathPoints, DuplicateNodeWithWires, DuplicateNodesWithWires, DuplicateObjectIds,
    DuplicateObjects,
    EnsureGroupInterface, FrameImport, FrameMember, FrameSnapshot, FrameSyncMode, FrameWire,
    GroupNodes, GroupObjects, GroupObjectsNamed, HandleKeys, History, ImportFrames,
    ImportSharedNodes, LineEndpoint,
    MakeClippingMask, MakeClippingMaskNamed, MakeCompoundPath, MergeFrameFrom, MergePathPoints, ModalKind, MoveConnection,
    MoveConnectionSource, NewObject, NudgeDistance, NudgeObjectIds, NudgeSelection, OneShot,
    OpReject, OpResult, OutlineStroke, PasteObjects, PastePathSubpaths, PathfinderApply,
    PathfinderOp, PlaceNodeOnWire, ReleaseClippingMask, ReleaseCompoundPath, RemoveBlendLayer,
    RemoveCustomChannel, RenameObject, ReorderBlendLayer, ReorderObjectIds, ReorderSelection,
    ReplaceImageBytes, ReplaceImageItem, ReplaceObjectsWithImage, RerouteBundleSpec,
    ResizeHandle, RewireSocket, SpliceReroutesOnWires,
    ReplaceSvgBytes, SelectionGroupFrame, SetAiNodeOutput, SetAsciiArtboard, SetBookmark, SetCodeBlock, SetColorPalette, SetComicGrid, SetCopyFiles,
    SetDocumentMeta, SetDraw, SetFlow, SetFlowEnd, SetFrameSource, SetLine, SetMarkdown, SetNode, SetOcrNodeOutput,
    SetObjectMeta, SetObjectSize, SetObjectUrl, SetParents, SetPath, SetPathFillRule,
    SetPathFromBase, SetScheduledTasks, SetText, SetTodoList, StackMove, TextPathReplacement,
    TransformPathPoints, UngroupObjects, append_frame_snapshot, can_align_selection,
    can_distribute_selection, common_parent_frame, delete_path_points_from,
    extract_path_subpaths_world, extract_sibling_path_snap_geometries, hit_path_fill_contours,
    merge_frame_into_document, path_contours_fill_contains, path_points_world_aabb,
    transform_path_points, world_subpath_to_local,
};
pub use live::{
    DerivedCursorStep, LIVE_MAX_LINE_BYTES, LIVE_PROTOCOL_VERSION, LiveContextSnapshot,
    LiveInstanceInfo, LiveRequest, LiveResponse, LiveSelectionItem, LiveViewportSnapshot,
    LiveWireRequest, extract_derived_cursor_steps, generate_live_token, list_live_instances,
    list_live_instances_in_dir, now_epoch_ms, remove_instance_manifest, resolve_live_instance,
    resolve_live_instance_in_dir, write_instance_manifest, write_instance_manifest_in_dir,
};
pub use paths::AppPaths;
pub use schema::{
    DocumentInspect, FlowEndInspect, FlowInspect, FlowPointerInspect, InspectOptions,
    NodeCatalogEntry, ObjectInspect, SocketInfo, TransformInspect, WireInspect,
    build_session_snapshot, canonical_kind_name, collect_subtree_ids, decode_base64,
    default_payload_for_kind, encode_base64, flows_text,
    format_object_reference, inspect_document, inspect_document_with_options, inspect_flows,
    inspect_object, inspect_object_with_options, inspect_subtree, inspect_subtree_with_options,
    json_merge_patch, node_catalog, node_from_json, object_hierarchy_path, patch_existing_payload,
    payload_from_kind_and_json, payload_kind, payload_to_json, resolve_object_reference,
    split_duckx_reference, supported_payload_kinds,
};
pub use session::Session;
pub use share::{
    MAX_CUSTOM_NODE_JSON_BYTES, MAX_DECOMPRESSED_BYTES, MAX_SHARE_CODE_LEN, MAX_SHARED_CONNECTIONS,
    MAX_SHARED_NODES, ShareEncodeOptions, ShareEncodeOutput, ShareError, ShareScope,
    SharedConnection, SharedNode, SharedNodeGraph, decode_node_share_code, encode_nodes_share_code,
    extract_share_code_candidate, try_decode_node_share_code,
};
pub use style::{
    PresetSwatchLook, RecentArrowStyle, RecentComicGridStyle, RecentDrawLineStyle,
    RecentFlowStyle, RecentShapesStyle, RecentStyles, RecentTextStyle, StyleClipboard, StyleFamily,
    StylePreset, StylePresetFamily, StylePresetPayload, StylePresets, StyleSignature,
    apply_preset_to_payload, apply_style_from_payload, capture_preset_from_payload,
    copy_style_from, objects_sharing_style, preset_family_for_payload, preset_swatch_look,
    primary_style_fill, style_signature,
};
