//! `sockets` and `schema` subcommands for CLI/AI introspection.

use std::path::PathBuf;

use duckx_core::{
    AnimatedImage, BlendMode, CODE_LANGUAGES, Image, NodeKind, OutputImageFormat, Payload, Rgba,
    SUPPORTED_IMAGE_EXTENSIONS, SocketInfo, Svg, canonical_kind_name, content_digest,
    default_payload_for_kind, inspect_object, node_catalog, payload_to_json, socket_defs,
    supported_payload_kinds,
};
use serde::Serialize;

use crate::{CliError, load_package_from_path};

#[derive(Serialize)]
struct CommandDoc {
    cmd: &'static str,
    summary: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
}

fn command_catalog() -> Vec<CommandDoc> {
    vec![
        CommandDoc {
            cmd: "add_object",
            summary: "Create any non-asset payload or node:<kind> with partial data JSON.",
            required: &["name", "kind"],
            optional: &[
                "data",
                "x",
                "y",
                "rotation",
                "scale_x",
                "scale_y",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_path",
            summary: "Create a VectorPath directly from an SVG path `d` string (cubics, quadratics, arcs, multiple subpaths). Local coordinates are shifted to (0, 0) and translation is adjusted so world bounds are exact. `fill` and `stroke` accept any Paint (solid, linear, radial, conic, diamond, freeform).",
            required: &["name", "d"],
            optional: &[
                "x",
                "y",
                "fill_rule",
                "corner_radius",
                "fill",
                "stroke",
                "stroke_width",
                "stroke_align",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_rect",
            summary: "Create a rectangle VectorPath. `fill` and `stroke` accept any Paint: solid `{r,g,b,a}`, linear, radial, conic, diamond, or freeform gradient (see `schema --kind path`).",
            required: &["name", "width", "height"],
            optional: &[
                "x",
                "y",
                "corner_radius",
                "fill",
                "stroke",
                "stroke_width",
                "stroke_align",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_ellipse",
            summary: "Create an ellipse VectorPath. `fill` and `stroke` accept any Paint: solid `{r,g,b,a}`, linear, radial, conic, diamond, or freeform gradient (see `schema --kind path`).",
            required: &["name", "width", "height"],
            optional: &[
                "x",
                "y",
                "fill",
                "stroke",
                "stroke_width",
                "stroke_align",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_polygon",
            summary: "Create a regular polygon VectorPath. `fill` and `stroke` accept any Paint: solid `{r,g,b,a}`, linear, radial, conic, diamond, or freeform gradient (see `schema --kind path`).",
            required: &["name", "sides", "width", "height"],
            optional: &[
                "x",
                "y",
                "fill",
                "stroke",
                "stroke_width",
                "stroke_align",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_line",
            summary: "Create a line/arrow object between two world endpoints.",
            required: &["name", "from", "to"],
            optional: &[
                "stroke",
                "stroke_width",
                "arrow_start",
                "arrow_end",
                "stroke_dashed",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_flow",
            summary: "Create a smooth connector drawn above objects. Ends are {key, anchor?, pointer?} (anchor: auto4|auto8|n|ne|...|free:u,v; pointer: {u, v, note}) or {point: [x, y]}. direction: forward|backward|both|none.",
            required: &["from", "to"],
            optional: &["name", "direction", "label", "style", "as"],
        },
        CommandDoc {
            cmd: "set_flow_end",
            summary: "Replace the start (from) or end (to) of a flow with an end spec like add_flow.",
            required: &["key", "end", "spec"],
            optional: &[],
        },
        CommandDoc {
            cmd: "add_text",
            summary: "Create a text box.",
            required: &["name", "text"],
            optional: &[
                "x",
                "y",
                "width",
                "font_size",
                "color",
                "fill",
                "align",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_container",
            summary: "Create a Container (alias `add_frame`; stored as a nested `containers/<slug>_<key>/` folder in `.duckx` v4).",
            required: &["name"],
            optional: &[
                "x",
                "y",
                "width",
                "height",
                "fill",
                "stroke",
                "stroke_width",
                "corner_radius",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_node",
            summary: "Create a built-in processing node (or plugin node). kind \"noise\" is a procedural image (width, height, seed, scale, kind: perlin|simplex|value|worley|clouds|marble|wood|grunge|white|gaussian|film_grain, fractal, color_mode: grayscale|rgb|color_ramp|cell_color); kind \"tile\" repeats an image in a grid (size_mode: expand|keep_size, columns, rows, mirror_x, mirror_y, offset_x, offset_y); kind \"math\" (41 Blender ops, optional clamp, accepts Numbers or Images per pixel), \"vector_math\" (27 3D ops, space: unit|signed for normal maps), \"map_range\" (linear|stepped|smoothstep|smootherstep), and \"clamp\" (min_max|range) support both scalar and per-pixel image workflows. Wire to image_output and render with render-node.",
            required: &["name", "kind"],
            optional: &[
                "params",
                "output",
                "collapsed",
                "x",
                "y",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_custom_node",
            summary: "Create a CustomNodeData node (supports `model_file` params and tagged `Handle` sockets).",
            required: &["name", "custom"],
            optional: &["x", "y", "parent_key", "as"],
        },
        CommandDoc {
            cmd: "add_image",
            summary: "Import an image from file_path or bytes_base64 (auto-detects dimensions if omitted).",
            required: &["name"],
            optional: &[
                "file_path",
                "bytes_base64",
                "width",
                "height",
                "x",
                "y",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_animated_image",
            summary: "Import a multi-frame animated image (GIF, Animated WebP, APNG) from file_path or bytes_base64.",
            required: &["name"],
            optional: &[
                "file_path",
                "bytes_base64",
                "width",
                "height",
                "x",
                "y",
                "playing",
                "current_frame",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "add_svg",
            summary: "Import an SVG from svg string, file_path, or bytes_base64.",
            required: &["name"],
            optional: &[
                "svg",
                "file_path",
                "bytes_base64",
                "width",
                "height",
                "color",
                "preserve_colors",
                "x",
                "y",
                "parent_key",
                "as",
            ],
        },
        CommandDoc {
            cmd: "patch_object",
            summary: "Partially merge-patch an existing object's payload or node params/output. On `path` objects, `fill` and `stroke` accept any Paint (solid `{r,g,b,a}` or `#RGB`/`#RGBA`/`#RRGGBB`/`#RRGGBBAA`, linear, radial, conic, diamond, freeform).",
            required: &["key", "patch"],
            optional: &[],
        },
        CommandDoc {
            cmd: "set_transform",
            summary: "Update translation, rotation (radians), or scale on an object.",
            required: &["key"],
            optional: &["x", "y", "rotation", "scale_x", "scale_y"],
        },
        CommandDoc {
            cmd: "set_size",
            summary: "Resize an object's world frame width and height.",
            required: &["key", "width", "height"],
            optional: &[],
        },
        CommandDoc {
            cmd: "set_url",
            summary: "Attach or clear an embedded hyperlink URL.",
            required: &["key"],
            optional: &["url"],
        },
        CommandDoc {
            cmd: "set_parents",
            summary: "Reparent objects to containers, groups, or root. Flows can be parented to a Container only when all attached targets reside inside it.",
            required: &["changes"],
            optional: &[],
        },
        CommandDoc {
            cmd: "replace_image",
            summary: "Replace an image object's bytes from file_path or bytes_base64.",
            required: &["key"],
            optional: &["file_path", "bytes_base64", "width", "height"],
        },
        CommandDoc {
            cmd: "delete_by_keys",
            summary: "Delete objects by persistent key.",
            required: &["keys"],
            optional: &[],
        },
        CommandDoc {
            cmd: "copy_by_keys",
            summary: "Copy objects (including container/group/node-group members and internal links) into the session clipboard and optionally write a `.duckxclip` package to `out_path`.",
            required: &["keys"],
            optional: &["out_path"],
        },
        CommandDoc {
            cmd: "cut_by_keys",
            summary: "Copy objects into the session clipboard (and optional `out_path` `.duckxclip`), then delete them in one undoable step.",
            required: &["keys"],
            optional: &["out_path"],
        },
        CommandDoc {
            cmd: "paste",
            summary: "Paste objects from `bundle_base64`, `from_path`, or the session clipboard (desktop clipboard in `--live` mode). Defaults to offset (+24, +24) unless `in_place: true` or `x`/`y` are provided.",
            required: &[],
            optional: &["x", "y", "offset_x", "offset_y", "in_place", "from_path", "bundle_base64", "as"],
        },
        CommandDoc {
            cmd: "duplicate_by_keys",
            summary: "Clone objects with optional offset without changing selection.",
            required: &["keys"],
            optional: &["offset_x", "offset_y", "as"],
        },
        CommandDoc {
            cmd: "duplicate_nodes_with_wires",
            summary: "Clone one or more nodes preserving internal wires and reconnecting external incoming wires.",
            required: &["keys"],
            optional: &["offset_x", "offset_y", "as"],
        },
        CommandDoc {
            cmd: "group_by_keys",
            summary: "Group objects into a persistent Group (optional custom `name`, defaults to \"Group\").",
            required: &["keys"],
            optional: &["name", "as"],
        },
        CommandDoc {
            cmd: "ungroup_by_key",
            summary: "Ungroup a Group into its members.",
            required: &["key"],
            optional: &["as"],
        },
        CommandDoc {
            cmd: "make_clipping_mask",
            summary: "Create a Clip Group using the front-most path as mask (optional custom `name`, defaults to \"Group\").",
            required: &["keys"],
            optional: &["name", "as"],
        },
        CommandDoc {
            cmd: "release_clipping_mask",
            summary: "Convert a Clip Group back into a plain Group.",
            required: &["key"],
            optional: &[],
        },
        CommandDoc {
            cmd: "reorder_by_keys",
            summary: "Change z-order (front, forward, backward, back).",
            required: &["keys", "movement"],
            optional: &[],
        },
        CommandDoc {
            cmd: "align_by_keys",
            summary: "Align objects (left, center_h, right, top, center_v, bottom).",
            required: &["keys", "kind"],
            optional: &["target", "key_object"],
        },
        CommandDoc {
            cmd: "distribute_by_keys",
            summary: "Distribute >=3 objects evenly (horizontal, vertical).",
            required: &["keys", "kind"],
            optional: &[],
        },
        CommandDoc {
            cmd: "nudge_by_keys",
            summary: "Nudge objects by (dx, dy) in world units.",
            required: &["keys", "dx", "dy"],
            optional: &[],
        },
        CommandDoc {
            cmd: "pathfinder",
            summary: "Boolean pathfinder operation (unite, subtract, intersect, exclude, divide, trim, merge, crop).",
            required: &["op", "keys"],
            optional: &["as"],
        },
        CommandDoc {
            cmd: "make_compound_path",
            summary: "Combine paths into a compound path with fill_rule (evenodd, nonzero).",
            required: &["keys"],
            optional: &["fill_rule", "as"],
        },
        CommandDoc {
            cmd: "release_compound_path",
            summary: "Split a compound path into separate objects.",
            required: &["key"],
            optional: &["as"],
        },
        CommandDoc {
            cmd: "outline_stroke",
            summary: "Convert path strokes into filled outlines.",
            required: &["keys"],
            optional: &[],
        },
        CommandDoc {
            cmd: "set_path_fill_rule",
            summary: "Set fill_rule (evenodd, nonzero) on a path.",
            required: &["key", "fill_rule"],
            optional: &[],
        },
        CommandDoc {
            cmd: "merge_path_points",
            summary: "Merge adjacent anchors, close open contour endpoints, or weld two open contours.",
            required: &["key", "points"],
            optional: &[],
        },
        CommandDoc {
            cmd: "align_path_points",
            summary: "Align 2+ anchors of a path (left, center_h, right, top, center_v, bottom).",
            required: &["key", "points", "kind"],
            optional: &["key_point"],
        },
        CommandDoc {
            cmd: "distribute_path_points",
            summary: "Distribute 3+ anchors of a path evenly (horizontal, vertical).",
            required: &["key", "points", "kind"],
            optional: &[],
        },
        CommandDoc {
            cmd: "transform_path_points",
            summary: "Scale, rotate, and translate selected path anchors (and their handles) in world space.",
            required: &["key", "points"],
            optional: &["pivot", "scale", "rotation", "translation"],
        },
        CommandDoc {
            cmd: "delete_path_points",
            summary: "Delete selected anchors from a path (drops empty contours or removes the path object if empty).",
            required: &["key", "points"],
            optional: &[],
        },
        CommandDoc {
            cmd: "paste_path_subpaths",
            summary: "Append one or more world-space subpaths into an existing path object.",
            required: &["key", "subpaths"],
            optional: &[],
        },
        CommandDoc {
            cmd: "move_by_key",
            summary: "Set object translation (x, y).",
            required: &["key", "x", "y"],
            optional: &[],
        },
        CommandDoc {
            cmd: "rename_by_key",
            summary: "Rename an object.",
            required: &["key", "name"],
            optional: &[],
        },
        CommandDoc {
            cmd: "set_object_meta",
            summary: "Set or clear an object metadata key (null removes).",
            required: &["key", "meta_key"],
            optional: &["value"],
        },
        CommandDoc {
            cmd: "set_document_meta",
            summary: "Set or clear a document metadata key (null removes).",
            required: &["meta_key"],
            optional: &["value"],
        },
        CommandDoc {
            cmd: "connect_by_keys",
            summary: "Wire an output socket to an input socket.",
            required: &["from_key", "from_socket", "to_key", "to_socket"],
            optional: &[],
        },
        CommandDoc {
            cmd: "rewire_by_keys",
            summary: "Atomically replace an existing input wire and connect a new source.",
            required: &["from_key", "from_socket", "to_key", "to_socket"],
            optional: &[],
        },
        CommandDoc {
            cmd: "disconnect_by_keys",
            summary: "Disconnect a wire (supports optional from_key/from_socket for multi-input sockets).",
            required: &["to_key", "to_socket"],
            optional: &["from_key", "from_socket"],
        },
        CommandDoc {
            cmd: "group_nodes_by_keys",
            summary: "Group nodes into a NodeGroup with auto-exposed interface ports.",
            required: &["keys"],
            optional: &["as"],
        },
        CommandDoc {
            cmd: "place_node_on_wire",
            summary: "Splice a new node onto an existing connection.",
            required: &["name", "kind", "to_key", "to_socket"],
            optional: &["params", "from_key", "from_socket", "x", "y", "as"],
        },
        CommandDoc {
            cmd: "dissolve_reroute",
            summary: "Remove a reroute hub and reconnect its input directly to every outgoing target.",
            required: &["key"],
            optional: &[],
        },
        CommandDoc {
            cmd: "bundle_wires_with_reroute",
            summary: "Bundle outgoing wires from one output socket through a new reroute hub.",
            required: &["from_key", "from_socket"],
            optional: &["targets", "name", "x", "y", "as"],
        },
        CommandDoc {
            cmd: "select_by_keys",
            summary: "Set session selection to the given keys.",
            required: &["keys"],
            optional: &[],
        },
        CommandDoc {
            cmd: "undo",
            summary: "Undo the last committed edit.",
            required: &[],
            optional: &[],
        },
        CommandDoc {
            cmd: "redo",
            summary: "Redo the last undone edit.",
            required: &[],
            optional: &[],
        },
        CommandDoc {
            cmd: "begin_transaction",
            summary: "Start grouping subsequent commands into one undo step.",
            required: &[],
            optional: &["label"],
        },
        CommandDoc {
            cmd: "commit_transaction",
            summary: "Commit the active transaction as one undo step.",
            required: &[],
            optional: &[],
        },
        CommandDoc {
            cmd: "abort_transaction",
            summary: "Roll back the active transaction.",
            required: &[],
            optional: &[],
        },
        CommandDoc {
            cmd: "place_relative",
            summary: "Position an object relative to an anchor object (right_of, left_of, below, above, inside_center, inside_top_left, inside_top_right, inside_bottom_left, inside_bottom_right).",
            required: &["key", "anchor_key", "relation"],
            optional: &["gap", "align"],
        },
        CommandDoc {
            cmd: "stack_layout",
            summary: "Arrange objects in a row or column with uniform gap, cross-axis align, and optional parent Container fit.",
            required: &["keys", "direction"],
            optional: &["gap", "align", "padding", "container_key", "fit_container", "frame_key", "fit_frame"],
        },
        CommandDoc {
            cmd: "import_share_code",
            summary: "Decode a node share code (or URL/hash containing one) and import its nodes and wires centered at (x, y).",
            required: &["code"],
            optional: &["x", "y", "as"],
        },
        CommandDoc {
            cmd: "remove_blend_layer",
            summary: "Remove a layer at `index` from a Layers (`blending_effect`) node and shift higher layer wires down.",
            required: &["key", "index"],
            optional: &[],
        },
        CommandDoc {
            cmd: "reorder_blend_layer",
            summary: "Move a layer from `from_index` to `to_index` on a Layers (`blending_effect`) node and remap connected wires.",
            required: &["key", "from_index", "to_index"],
            optional: &[],
        },
        CommandDoc {
            cmd: "set_comic_panel_fill",
            summary: "Set or clear (`null`/omitted) the per-panel fill color override on a `comic_grid` leaf.",
            required: &["key", "leaf_id"],
            optional: &["fill"],
        },
        CommandDoc {
            cmd: "ascii_image_convert",
            summary: "Convert an image file (`path`) or canvas image (`image_key`) into a new or existing `ascii_artboard` (`standard`, `detailed`, `blocks`, `minimal`, `binary`, `dots`, `braille`, `edge`, `custom`; optional dithering).",
            required: &[],
            optional: &[
                "path",
                "image_key",
                "target_key",
                "name",
                "x",
                "y",
                "parent_key",
                "charset",
                "custom_chars",
                "dither",
                "width",
                "height",
                "brightness",
                "contrast",
                "invert",
                "threshold",
                "resize_board",
                "as",
            ],
        },
        CommandDoc {
            cmd: "ascii_edit",
            summary: "Run a drawing, banner, UI stamp, or transform op (`banner`, `stamp`, `arrow`, `line`, `rect`, `fill_rect`, `ellipse`, `diamond`, `table`, `tree`, `paste`, `flip_h`, `flip_v`, `trim`, `clear`, `resize`) on an `ascii_artboard`.",
            required: &["key", "op"],
            optional: &[
                "x",
                "y",
                "x1",
                "y1",
                "width",
                "height",
                "text",
                "stamp",
                "font",
                "style",
                "ch",
                "padding",
                "resize_to_fit",
            ],
        },
        CommandDoc {
            cmd: "ascii_layer",
            summary: "Manage non-destructive Object & Layer entries (`add`, `update`, `delete`, `duplicate`, `reorder`, `flatten`) inside an `ascii_artboard` with solid or gradient fill (`none`, `blank`, `<char>`, `gradient:<dir>:[reverse:]<ramp>`), stroke ASCII/box style, border radius, shadow, alignment, and banner font.",
            required: &["key", "action"],
            optional: &[
                "layer_id",
                "name",
                "layer_type",
                "x",
                "y",
                "width",
                "height",
                "x1",
                "y1",
                "fill",
                "stroke",
                "border_radius",
                "shadow",
                "merge_junctions",
                "elbow",
                "arrow_start",
                "arrow_end",
                "text",
                "align",
                "banner_font",
                "stamp",
                "visible",
                "locked",
                "to_index",
            ],
        },
    ]
}

fn resolve_kind_payload(kind: &str) -> Result<Payload, CliError> {
    let trimmed = kind.trim();
    let canonical = canonical_kind_name(trimmed);
    match canonical {
        "image" => Ok(Payload::Image(Image {
            asset: content_digest(b""),
            width: 100.0,
            height: 100.0,
            pip_state: None,
            url: None,
            opacity: 1.0,
        })),
        "animated_image" => Ok(Payload::AnimatedImage(AnimatedImage {
            asset: content_digest(b""),
            width: 100.0,
            height: 100.0,
            url: None,
            opacity: 1.0,
            playing: true,
            current_frame: 0,
        })),
        "svg" => Ok(Payload::Svg(Svg {
            asset: content_digest(b""),
            width: 100.0,
            height: 100.0,
            color: Rgba::BLACK,
            preserve_colors: true,
            url: None,
        })),
        _ => {
            if let Some(nk) = NodeKind::parse(trimmed).filter(|k| *k != NodeKind::Custom) {
                return Ok(Payload::Node(duckx_core::NodePayload::new(nk)));
            }
            default_payload_for_kind(trimmed).map_err(CliError::not_found)
        }
    }
}

fn socket_infos_for_payload(payload: &Payload) -> Vec<SocketInfo> {
    socket_defs(payload)
        .iter()
        .map(|def| SocketInfo {
            key: def.key.as_str().to_string(),
            ty: def.ty,
            dir: def.dir,
            multi: def.multi,
            mask: def.mask,
            handle_tag: def.handle_tag.map(|t| t.as_str().to_string()),
        })
        .collect()
}

pub(crate) fn cmd_sockets(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut key: Option<String> = None;
    let mut name: Option<String> = None;
    let mut ref_selector: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut live = false;
    let mut live_target: Option<String> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--key`"))?;
                key = Some(v.clone());
            }
            "--name" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--name`"))?;
                name = Some(v.clone());
            }
            "--ref" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--ref`"))?;
                ref_selector = Some(v.clone());
            }
            "--kind" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--kind`"))?;
                kind = Some(v.clone());
            }
            "--live" => live = true,
            "--live-target" | "--target" | "-t" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--live-target`"))?;
                live_target = Some(v.clone());
                live = true;
            }
            "--json" => as_json = true,
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `sockets`"
                )));
            }
            arg => {
                if file.is_none() {
                    file = Some(PathBuf::from(arg));
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `sockets`",
                    ));
                }
            }
        }
        i += 1;
    }

    if live {
        if kind.is_some() {
            return Err(CliError::usage(
                "`sockets --kind` cannot be combined with `--live`",
            ));
        }
        let target_hint = live_target.or_else(|| file.as_ref().map(|p| p.display().to_string()));
        let inst = duckx_core::live::resolve_live_instance(target_hint.as_deref())
            .map_err(CliError::not_found)?;
        let keys = key.into_iter().collect();
        let data = crate::live_client::send_live_request(
            &inst,
            duckx_core::live::LiveRequest::Inspect {
                mode: "sockets".to_string(),
                ref_selector,
                tree: false,
                keys,
                kind: None,
                name,
                parent: None,
                in_rect: None,
                in_viewport: false,
                full: false,
                sockets: true,
                text: false,
                width: None,
                height: None,
            },
        )?;
        let raw_sockets = data
            .get("sockets")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]));
        if as_json {
            return serde_json::to_string_pretty(&raw_sockets)
                .map_err(|e| CliError::parse(e.to_string()));
        }
        let Some(arr) = raw_sockets.as_array() else {
            return Ok("No sockets\n".to_string());
        };
        if arr.is_empty() {
            return Ok("No sockets\n".to_string());
        }
        let mut out = String::new();
        for s in arr {
            let sk = s.get("key").and_then(|v| v.as_str()).unwrap_or("");
            let dir = s.get("dir").and_then(|v| v.as_str()).unwrap_or("");
            let ty = s.get("ty").and_then(|v| v.as_str()).unwrap_or("");
            let tag = s
                .get("handle_tag")
                .and_then(|v| v.as_str())
                .map(|t| format!(": {t}"))
                .unwrap_or_default();
            let multi = s.get("multi").and_then(|v| v.as_bool()).unwrap_or(false);
            let mask = s.get("mask").and_then(|v| v.as_bool()).unwrap_or(false);
            out.push_str(&format!(
                "  {} ({}, {}{}{}{})\n",
                sk,
                dir,
                ty,
                tag,
                if multi { ", multi" } else { "" },
                if mask { ", mask" } else { "" }
            ));
        }
        return Ok(out);
    }

    let sockets = if let Some(kind_str) = kind {
        if file.is_some() || key.is_some() || name.is_some() || ref_selector.is_some() {
            return Err(CliError::usage(
                "`sockets --kind` cannot be combined with <file.duckx>, `--ref`, `--key`, or `--name`",
            ));
        }
        let payload = resolve_kind_payload(&kind_str)?;
        socket_infos_for_payload(&payload)
    } else {
        let path = file.ok_or_else(|| {
            CliError::usage(
                "Provide `--kind <kind>`, `<file.duckx> --key <key>`, or `--live --ref <selector>`",
            )
        })?;
        let loaded = load_package_from_path(&path)?;
        let id = if let Some(sel) = &ref_selector {
            duckx_core::resolve_object_reference(&loaded.document, sel)
                .into_iter()
                .next()
                .ok_or_else(|| CliError::not_found(format!("Object matching `{sel}` not found")))?
        } else if let Some(k) = &key {
            loaded
                .document
                .object_by_key(k)
                .ok_or_else(|| CliError::not_found(format!("Object key `{k}` not found")))?
        } else if let Some(n) = &name {
            loaded
                .document
                .objects_by_name(n)
                .into_iter()
                .next()
                .ok_or_else(|| CliError::not_found(format!("Object named `{n}` not found")))?
        } else {
            return Err(CliError::usage(
                "Missing `--ref`, `--key <key>`, or `--name <name>` for `sockets <file.duckx>`",
            ));
        };
        inspect_object(&loaded.document, id, false)
            .ok_or_else(|| CliError::not_found("Object payload missing"))?
            .sockets
    };

    if as_json {
        serde_json::to_string_pretty(&sockets).map_err(|e| CliError::parse(e.to_string()))
    } else if sockets.is_empty() {
        Ok("No sockets\n".to_string())
    } else {
        let mut out = String::new();
        for s in sockets {
            let tag = s
                .handle_tag
                .as_deref()
                .map(|t| format!(": {t}"))
                .unwrap_or_default();
            out.push_str(&format!(
                "  {} ({:?}, {:?}{}{}{})\n",
                s.key,
                s.dir,
                s.ty,
                tag,
                if s.multi { ", multi" } else { "" },
                if s.mask { ", mask" } else { "" }
            ));
        }
        Ok(out)
    }
}

pub(crate) fn cmd_schema(args: &[String]) -> Result<String, CliError> {
    let mut kind: Option<String> = None;
    let mut cmd: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--kind" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--kind`"))?;
                kind = Some(v.clone());
            }
            "--cmd" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--cmd`"))?;
                cmd = Some(v.clone());
            }
            "--json" => {}
            "--help" | "-h" => {
                return Ok(crate::subcommand_usage("schema")
                    .expect("schema usage")
                    .to_string());
            }
            arg if arg.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{arg}` for `schema`"
                )));
            }
            arg => {
                if kind.is_none() && cmd.is_none() {
                    kind = Some(arg.to_string());
                } else {
                    return Err(CliError::usage(
                        "Unexpected extra positional argument for `schema`",
                    ));
                }
            }
        }
        i += 1;
    }

    if kind.is_some() && cmd.is_some() {
        return Err(CliError::usage(
            "`--kind` and `--cmd` are mutually exclusive for `schema`",
        ));
    }

    if let Some(cmd_name) = cmd {
        let raw = cmd_name.trim();
        let needle = if raw.eq_ignore_ascii_case("add_frame") {
            "add_container"
        } else {
            raw
        };
        let entry = command_catalog()
            .into_iter()
            .find(|doc| doc.cmd.eq_ignore_ascii_case(needle))
            .ok_or_else(|| CliError::not_found(format!("Unknown command `{needle}`")))?;
        let value = serde_json::json!({
            "cmd": entry.cmd,
            "summary": entry.summary,
            "required": entry.required,
            "optional": entry.optional,
            "batch_ref_syntax": "Use `\"as\": \"alias\"` on any creation/group/duplicate/pathfinder command and reference `\"$alias\"` or `\"$alias[0]\"` in subsequent commands. `exec` returns bound aliases in `aliases` (when non-empty). Commands taking object keys also accept unique `ref` selectors (`\"Parent/Child\"`, unique `\"Name\"`, or `\"Name#key\"`).",
            "color_format": "Rgba accepts `{ \"r\", \"g\", \"b\", \"a\" }` (0..=1) or CSS hex strings (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`).",
        });
        return serde_json::to_string_pretty(&value).map_err(|e| CliError::parse(e.to_string()));
    }

    if let Some(kind_str) = kind {
        let payload = resolve_kind_payload(&kind_str)?;
        let (canonical, default_data) = match canonical_kind_name(kind_str.trim()) {
            "image" => (
                "image".to_string(),
                serde_json::json!({
                    "create_via": "add_image",
                    "fields": {
                        "file_path": "string (optional, mutually exclusive with bytes_base64)",
                        "bytes_base64": "string (optional, mutually exclusive with file_path)",
                        "width": "number (optional, auto-detected)",
                        "height": "number (optional, auto-detected)"
                    },
                    "patchable_fields": {
                        "opacity": 1.0,
                        "url": null
                    },
                    "supported_extensions": SUPPORTED_IMAGE_EXTENSIONS
                }),
            ),
            "animated_image" => (
                "animated_image".to_string(),
                serde_json::json!({
                    "create_via": "add_animated_image",
                    "fields": {
                        "file_path": "string (optional, mutually exclusive with bytes_base64)",
                        "bytes_base64": "string (optional, mutually exclusive with file_path)",
                        "width": "number (optional, auto-detected)",
                        "height": "number (optional, auto-detected)",
                        "playing": true,
                        "current_frame": 0
                    },
                    "patchable_fields": {
                        "opacity": 1.0,
                        "url": null,
                        "playing": true,
                        "current_frame": 0
                    },
                    "supported_formats": ["gif", "webp", "apng", "png"]
                }),
            ),
            "svg" => (
                "svg".to_string(),
                serde_json::json!({
                    "create_via": "add_svg",
                    "fields": {
                        "svg": "string (UTF-8 SVG XML, optional)",
                        "file_path": "string (optional)",
                        "bytes_base64": "string (optional)",
                        "width": 120.0,
                        "height": 120.0,
                        "preserve_colors": true
                    },
                    "patchable_fields": {
                        "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 },
                        "preserve_colors": true,
                        "url": null
                    }
                }),
            ),
            _ => payload_to_json(&payload),
        };
        let sockets = socket_infos_for_payload(&payload);
        let mut value = serde_json::json!({
            "kind": canonical,
            "default_data": default_data,
            "sockets": sockets,
        });
        if let Payload::Node(ref node) = payload {
            let map = value.as_object_mut().expect("schema object");
            map.insert(
                "category".to_string(),
                serde_json::json!(node.kind().category().as_str()),
            );
            if let Some(sub) = node.kind().subcategory() {
                map.insert("subcategory".to_string(), serde_json::json!(sub.as_str()));
            }
            if node.kind() == NodeKind::PhotoMask {
                map.insert(
                    "notes".to_string(),
                    serde_json::json!(
                        "linear_gradient polarity: `start` -> `end` evaluates from 1.0 (white) to 0.0 (black). Set `invert: true` to ramp from 0.0 to 1.0 (e.g., when blending A -> B in `mix`)."
                    ),
                );
            }
        }
        if canonical == "path" {
            value.as_object_mut().expect("schema object").insert(
                "paint_formats".to_string(),
                serde_json::json!({
                    "solid": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 },
                    "solid_hex": "#RGB | #RGBA | #RRGGBB | #RRGGBBAA (accepted anywhere Rgba is deserialized)",
                    "linear": {
                        "kind": "linear",
                        "start": [0.0, 0.5],
                        "end": [1.0, 0.5],
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ],
                        "spread": "pad | reflect | repeat (optional, default pad)",
                        "transform": "[sx, ky, kx, sy, tx, ty] (optional)"
                    },
                    "radial": {
                        "kind": "radial",
                        "center": [0.5, 0.5],
                        "radius": 0.5,
                        "focal": "[x, y] (optional, defaults to center)",
                        "focal_radius": "f32 (optional, default 0.0)",
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
                        ],
                        "spread": "pad | reflect | repeat (optional, default pad)",
                        "transform": "[sx, ky, kx, sy, tx, ty] (optional)"
                    },
                    "conic": {
                        "kind": "conic",
                        "center": [0.5, 0.5],
                        "angle": "f32 degrees (optional, default 0.0)",
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ],
                        "spread": "pad | reflect | repeat (optional, default pad)",
                        "transform": "[sx, ky, kx, sy, tx, ty] (optional)"
                    },
                    "diamond": {
                        "kind": "diamond",
                        "center": [0.5, 0.5],
                        "radius": 0.5,
                        "angle": "f32 degrees (optional, default 0.0)",
                        "stops": [
                            { "offset": 0.0, "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 } },
                            { "offset": 1.0, "color": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 } }
                        ],
                        "spread": "pad | reflect | repeat (optional, default pad)",
                        "transform": "[sx, ky, kx, sy, tx, ty] (optional)"
                    },
                    "freeform": {
                        "kind": "freeform",
                        "falloff": "f32 IDW exponent 0.5..=6.0 (optional, default 2.0; lower = smoother)",
                        "points": [
                            { "pos": [0.2, 0.2], "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "spread": "f32 (optional, default 1.0)" },
                            { "pos": [0.8, 0.8], "color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 } }
                        ],
                        "transform": "[sx, ky, kx, sy, tx, ty] (optional)"
                    }
                }),
            );
        }
        if canonical == "code_block" {
            let langs: Vec<serde_json::Value> = CODE_LANGUAGES
                .iter()
                .map(|l| serde_json::json!({ "id": l.id, "label": l.label, "default_ext": l.default_ext }))
                .collect();
            value
                .as_object_mut()
                .expect("schema object")
                .insert("code_languages".to_string(), serde_json::json!(langs));
        }
        if matches!(
            payload,
            Payload::Node(ref node) if node.kind() == NodeKind::ImageOutput
        ) {
            let formats: Vec<&'static str> =
                OutputImageFormat::ALL.iter().map(|f| f.as_str()).collect();
            value
                .as_object_mut()
                .expect("schema object")
                .insert("output_formats".to_string(), serde_json::json!(formats));
        }
        if matches!(
            payload,
            Payload::Node(ref node) if node.kind() == NodeKind::BlendingEffect
        ) {
            let modes: Vec<&'static str> = BlendMode::ALL.iter().map(|m| m.as_str()).collect();
            value
                .as_object_mut()
                .expect("schema object")
                .insert("blend_modes".to_string(), serde_json::json!(modes));
        }
        return serde_json::to_string_pretty(&value).map_err(|e| CliError::parse(e.to_string()));
    }

    let blend_modes: Vec<&'static str> = BlendMode::ALL.iter().map(|m| m.as_str()).collect();
    let output_image_formats: Vec<&'static str> =
        OutputImageFormat::ALL.iter().map(|f| f.as_str()).collect();
    let code_languages: Vec<serde_json::Value> = CODE_LANGUAGES
        .iter()
        .map(|l| serde_json::json!({ "id": l.id, "label": l.label, "default_ext": l.default_ext }))
        .collect();
    let value = serde_json::json!({
        "payload_kinds": supported_payload_kinds(),
        "batch_ref_syntax": "Use `\"as\": \"alias\"` on any creation/group/duplicate/pathfinder command and reference `\"$alias\"` or `\"$alias[0]\"` in subsequent commands. `exec` returns bound aliases in `aliases` (when non-empty). Commands taking object keys also accept unique `ref` selectors (`\"Parent/Child\"`, unique `\"Name\"`, or `\"Name#key\"`).",
        "color_format": "Rgba accepts `{ \"r\", \"g\", \"b\", \"a\" }` (0..=1) or CSS hex strings (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`).",
        "commands": command_catalog(),
        "nodes": node_catalog(),
        "blend_modes": blend_modes,
        "supported_image_extensions": SUPPORTED_IMAGE_EXTENSIONS,
        "output_image_formats": output_image_formats,
        "code_languages": code_languages,
    });
    serde_json::to_string_pretty(&value).map_err(|e| CliError::parse(e.to_string()))
}
