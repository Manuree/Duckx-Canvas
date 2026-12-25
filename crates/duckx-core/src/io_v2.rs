//! `.duckx` package version 2 archive layout and serialization.
//!
//! Zip layout:
//! - `manifest.json`
//! - `canvas.json`
//! - `objects.json`
//! - `graph/nodes.json`
//! - `graph/wires.json`
//! - `assets/<sha256>.<ext>`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};
#[cfg(test)]
use std::io::Write;
use std::sync::Arc;

use chrono::DateTime;
#[cfg(test)]
use chrono::Local;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use zip::write::SimpleFileOptions;
use zip::ZipArchive;
#[cfg(test)]
use zip::{CompressionMethod, ZipWriter};

use crate::data::{
    AxialFringe, BlankBackground, BlankGradient, BlankGradientStop, BlankUnit, BlendLayer,
    BlendMode, BokehShape, ChannelMode, ClampMode, ColorRampColorMode, ColorRampHueInterpolation,
    ColorRampInterpolation, ColorRampParams, ColorRampStop, CompareDataType, CompareOp,
    CompareVecMode, CustomNodeData,
    DEFAULT_COLOR_RAMP_FACTOR, DEFAULT_COMPARE_EPSILON, Document, FilterMode, GroupPort,
    GroupPortNumberConfig, GroupPortValue, LensEffects, LogicOp, MapRangeInterpolation, MathOp,
    NodeGroupData, NodeKind,
    NodeParams, NodePayload, NoiseColorMode, NoiseDimension, NoiseFractal, NoiseKind, NoiseMetric,
    NoiseParams, OutputSettings, Payload, PreviewResolution, RASTER_SCALE_DEFAULT, ResizeFilter,
    ResizeFit, SocketDir, SocketKey, SocketType, TileSizeMode, VectorMathOp, VectorSpace,
    VectorXyMode, WorleyFeature,
    default_blend_layer_name, sanitize_compare_epsilon, sanitize_raster_scale,
};
use crate::io::{
    DocumentMeta, FileComicNode, FilePayload, IoError, SavedView, file_payload_into_payload,
    parse_asset_name,
};
#[cfg(test)]
use crate::io::{SaveOptions, is_already_compressed_asset};
use crate::math::{Transform2D, Vec2};
use crate::{AssetId, ObjectId, PayloadId, content_digest};

pub(crate) const FORMAT: &str = "duckx";
pub(crate) const VERSION: u32 = 2;
pub(crate) const MANIFEST_PATH: &str = "manifest.json";
pub(crate) const CANVAS_PATH: &str = "canvas.json";
pub(crate) const OBJECTS_PATH: &str = "objects.json";
pub(crate) const NODES_PATH: &str = "graph/nodes.json";
pub(crate) const WIRES_PATH: &str = "graph/wires.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct V2Manifest {
    pub(crate) format: String,
    pub(crate) version: u32,
    #[serde(default)]
    pub(crate) app_name: String,
    #[serde(default)]
    pub(crate) app_version: String,
    pub(crate) saved_at: String,
    pub(crate) counts: V2Counts,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct V2Counts {
    pub(crate) objects: usize,
    pub(crate) nodes: usize,
    pub(crate) wires: usize,
    pub(crate) assets: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct V2Canvas {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) view: Option<SavedView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) selection: Vec<String>,
    #[serde(default)]
    pub(crate) order: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct V2Transform {
    pub(crate) position: [f32; 2],
    pub(crate) rotation: f32,
    pub(crate) scale: [f32; 2],
}

impl From<Transform2D> for V2Transform {
    fn from(t: Transform2D) -> Self {
        Self {
            position: [t.translation.x, t.translation.y],
            rotation: t.rotation,
            scale: [t.scale.x, t.scale.y],
        }
    }
}

impl From<V2Transform> for Transform2D {
    fn from(t: V2Transform) -> Self {
        Self {
            translation: Vec2::new(t.position[0], t.position[1]),
            rotation: t.rotation,
            scale: Vec2::new(t.scale[0], t.scale[1]),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V2Object {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    pub(crate) transform: V2Transform,
    pub(crate) data: serde_json::Value,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2AutoSettings {
    pub(crate) enabled: bool,
    pub(crate) delay_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum V2PreviewSettings {
    Percent { value: u8 },
    LongEdge { px: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2AutoSaveSettings {
    pub(crate) enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2OutputSettings {
    pub(crate) auto: V2AutoSettings,
    pub(crate) preview: V2PreviewSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) format: Option<String>,
    pub(crate) auto_save: V2AutoSaveSettings,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) file_name: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2InvertParams {
    pub(crate) amount: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2LevelsParams {
    pub(crate) in_black: f32,
    pub(crate) in_white: f32,
    pub(crate) gamma: f32,
    pub(crate) out_black: f32,
    pub(crate) out_white: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2EmptyParams {}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct V2GroupParams {
    #[serde(default)]
    pub(crate) next_index: u32,
    #[serde(default)]
    pub(crate) ports: Vec<V2GroupPort>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V2GroupPort {
    pub(crate) key: String,
    #[serde(default)]
    pub(crate) label: String,
    pub(crate) ty: String,
    pub(crate) dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) member: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) socket: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default_value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) precision: Option<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) unit: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) slider: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) integer: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) mask: bool,
}

fn group_port_value_to_v2(value: &GroupPortValue) -> Option<serde_json::Value> {
    match value {
        GroupPortValue::None => None,
        GroupPortValue::Number(v) => Some(serde_json::json!(*v)),
        GroupPortValue::Bool(b) => Some(serde_json::json!(*b)),
        GroupPortValue::Text(s) => Some(serde_json::json!(s)),
        GroupPortValue::Color([r, g, b, a]) => Some(serde_json::json!([*r, *g, *b, *a])),
        GroupPortValue::Vec2([x, y]) => Some(serde_json::json!([*x, *y])),
    }
}

fn group_port_value_from_v2(ty: SocketType, value: Option<serde_json::Value>) -> GroupPortValue {
    let Some(val) = value else {
        return GroupPortValue::default_for(ty);
    };
    match ty {
        SocketType::Number => val
            .as_f64()
            .map(|n| GroupPortValue::Number(n as f32))
            .unwrap_or_else(|| GroupPortValue::default_for(ty)),
        SocketType::Bool => val
            .as_bool()
            .map(GroupPortValue::Bool)
            .unwrap_or_else(|| GroupPortValue::default_for(ty)),
        SocketType::Text => val
            .as_str()
            .map(|s| GroupPortValue::Text(s.to_string()))
            .unwrap_or_else(|| GroupPortValue::default_for(ty)),
        SocketType::Color => {
            if let Some(arr) = val.as_array()
                && arr.len() >= 3
            {
                let ch = |idx: usize, fallback: f32| {
                    arr.get(idx)
                        .and_then(|v| v.as_f64())
                        .map(|n| n as f32)
                        .unwrap_or(fallback)
                };
                GroupPortValue::Color([ch(0, 1.0), ch(1, 1.0), ch(2, 1.0), ch(3, 1.0)])
            } else {
                GroupPortValue::default_for(ty)
            }
        }
        SocketType::Vec2 => {
            if let Some(arr) = val.as_array()
                && arr.len() >= 2
            {
                let x = arr[0].as_f64().map(|n| n as f32).unwrap_or(0.0);
                let y = arr[1].as_f64().map(|n| n as f32).unwrap_or(0.0);
                GroupPortValue::Vec2([x, y])
            } else {
                GroupPortValue::default_for(ty)
            }
        }
        SocketType::Image
        | SocketType::Path
        | SocketType::Style
        | SocketType::Object
        | SocketType::Handle
        | SocketType::Any => GroupPortValue::None,
    }
}

fn group_from_v2(parsed: V2GroupParams) -> NodeGroupData {
    let mut ports = Vec::new();
    for port in parsed.ports {
        let Some(key) = SocketKey::intern(&port.key) else {
            continue;
        };
        let socket = if port.socket.trim().is_empty() {
            SocketKey::VALUE
        } else if let Some(parsed_sock) = SocketKey::intern(&port.socket) {
            parsed_sock
        } else {
            continue;
        };
        let Some(ty) = SocketType::parse(&port.ty) else {
            continue;
        };
        let Some(dir) = SocketDir::parse(&port.dir) else {
            continue;
        };
        let defaults = GroupPortNumberConfig::default();
        let mut gp = GroupPort {
            key,
            label: port.label,
            ty,
            dir,
            member_key: port.member,
            socket,
            description: port.description,
            default_value: group_port_value_from_v2(ty, port.default_value),
            number: GroupPortNumberConfig {
                min: port.min.unwrap_or(defaults.min),
                max: port.max.unwrap_or(defaults.max),
                step: port.step.unwrap_or(defaults.step),
                precision: port.precision.unwrap_or(defaults.precision),
                unit: port.unit,
                slider: port.slider,
                integer: port.integer,
                mask: port.mask,
            },
        };
        gp.sanitize_default_value();
        ports.push(gp);
    }
    let next_index = parsed.next_index.max(
        ports
            .iter()
            .filter_map(|port| port.key.as_str().strip_prefix('g')?.parse::<u32>().ok())
            .max()
            .map(|n| n.saturating_add(1))
            .unwrap_or(0),
    );
    NodeGroupData { next_index, ports }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ValueParams {
    pub(crate) value: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2MathParams {
    pub(crate) op: String,
    pub(crate) a: f32,
    pub(crate) b: f32,
    #[serde(default)]
    pub(crate) c: f32,
    #[serde(default)]
    pub(crate) clamp: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2VectorMathParams {
    pub(crate) op: String,
    #[serde(default = "default_vector_space")]
    pub(crate) space: String,
    pub(crate) a: [f32; 3],
    pub(crate) b: [f32; 3],
    #[serde(default)]
    pub(crate) c: [f32; 3],
    #[serde(default = "default_one")]
    pub(crate) scale: f32,
}

fn default_vector_space() -> String {
    VectorSpace::Unit.as_str().to_string()
}

fn default_one() -> f32 {
    1.0
}

fn default_steps() -> f32 {
    4.0
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2MapRangeParams {
    pub(crate) interpolation: String,
    #[serde(default = "default_true")]
    pub(crate) clamp: bool,
    pub(crate) value: f32,
    pub(crate) from_min: f32,
    pub(crate) from_max: f32,
    pub(crate) to_min: f32,
    pub(crate) to_max: f32,
    #[serde(default = "default_steps")]
    pub(crate) steps: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ClampParams {
    pub(crate) mode: String,
    pub(crate) value: f32,
    pub(crate) min: f32,
    pub(crate) max: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2SourceParams {
    pub(crate) source: String,
}

fn default_color_channel_half() -> f32 {
    0.5
}

fn default_color_alpha_one() -> f32 {
    1.0
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ColorParams {
    #[serde(default = "default_color_channel_half")]
    pub(crate) r: f32,
    #[serde(default = "default_color_channel_half")]
    pub(crate) g: f32,
    #[serde(default = "default_color_channel_half")]
    pub(crate) b: f32,
    #[serde(default = "default_color_alpha_one")]
    pub(crate) a: f32,
    #[serde(default)]
    pub(crate) is_gradient: bool,
    #[serde(default)]
    pub(crate) gradient: Option<V2BlankGradient>,
}

fn default_color_ramp_color_mode() -> String {
    ColorRampColorMode::Rgb.as_str().to_string()
}

fn default_color_ramp_interpolation() -> String {
    ColorRampInterpolation::Linear.as_str().to_string()
}

fn default_color_ramp_hue_interpolation() -> String {
    ColorRampHueInterpolation::Near.as_str().to_string()
}

fn default_color_ramp_factor() -> f32 {
    DEFAULT_COLOR_RAMP_FACTOR
}

fn default_color_ramp_stops() -> Vec<V2ColorRampStop> {
    ColorRampParams::default()
        .stops
        .into_iter()
        .map(|s| V2ColorRampStop {
            position: s.position,
            r: s.r,
            g: s.g,
            b: s.b,
            a: s.a,
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ColorRampStop {
    pub(crate) position: f32,
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
    #[serde(default = "default_color_alpha_one")]
    pub(crate) a: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ColorRampParams {
    #[serde(default = "default_color_ramp_color_mode")]
    pub(crate) color_mode: String,
    #[serde(default = "default_color_ramp_interpolation")]
    pub(crate) interpolation: String,
    #[serde(default = "default_color_ramp_hue_interpolation")]
    pub(crate) hue_interpolation: String,
    #[serde(default = "default_color_ramp_factor")]
    pub(crate) factor: f32,
    #[serde(default = "default_color_ramp_stops")]
    pub(crate) stops: Vec<V2ColorRampStop>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BlankGradientStop {
    pub(crate) position: f32,
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
    pub(crate) a: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BlankGradient {
    pub(crate) angle: f32,
    pub(crate) stops: Vec<V2BlankGradientStop>,
}

fn default_v2_blank_gradient() -> V2BlankGradient {
    blank_gradient_to_v2(&BlankGradient::default())
}

fn blank_gradient_to_v2(gradient: &BlankGradient) -> V2BlankGradient {
    V2BlankGradient {
        angle: gradient.angle,
        stops: gradient
            .stops
            .iter()
            .map(|stop| V2BlankGradientStop {
                position: stop.position,
                r: stop.r,
                g: stop.g,
                b: stop.b,
                a: stop.a,
            })
            .collect(),
    }
}

fn blank_gradient_from_v2(gradient: V2BlankGradient) -> BlankGradient {
    BlankGradient {
        angle: gradient.angle,
        stops: gradient
            .stops
            .into_iter()
            .map(|stop| BlankGradientStop {
                position: stop.position,
                r: stop.r,
                g: stop.g,
                b: stop.b,
                a: stop.a,
            })
            .collect(),
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BlankParams {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) unit: String,
    pub(crate) ppi: f32,
    pub(crate) background: String,
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
    #[serde(default = "default_v2_blank_gradient")]
    pub(crate) gradient: V2BlankGradient,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ChannelsParams {
    pub(crate) mode: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) custom_channels: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2HslParams {
    pub(crate) hue: f32,
    pub(crate) saturation: f32,
    pub(crate) lightness: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ThresholdParams {
    pub(crate) threshold: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ChromaKeyParams {
    pub(crate) key_r: f32,
    pub(crate) key_g: f32,
    pub(crate) key_b: f32,
    pub(crate) similarity: f32,
    pub(crate) smoothness: f32,
    pub(crate) spill: f32,
    pub(crate) clip_black: f32,
    pub(crate) clip_white: f32,
    pub(crate) choke: f32,
    pub(crate) feather: f32,
    pub(crate) invert_matte: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2FilterParams {
    pub(crate) filter: String,
    pub(crate) radius: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2ResizeParams {
    pub(crate) filter: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) lock_ratio: bool,
    /// Empty or `pixels` on older files. `scale` and `long_edge` are the other fits.
    #[serde(default, skip_serializing_if = "is_default_resize_fit")]
    pub(crate) fit: String,
    #[serde(
        default = "default_resize_scale",
        skip_serializing_if = "is_default_resize_scale"
    )]
    pub(crate) scale: f32,
    #[serde(
        default = "default_resize_long_edge",
        skip_serializing_if = "is_default_resize_long_edge"
    )]
    pub(crate) long_edge: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BlendLayer {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) name: String,
    #[serde(default = "default_blend_mode_str")]
    pub(crate) mode: String,
    #[serde(default = "default_blend_opacity")]
    pub(crate) opacity: f32,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub(crate) visible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) collapsed: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BlendParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) layers: Option<Vec<V2BlendLayer>>,
    /// Legacy single-layer mode field (read for backward compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mode: Option<String>,
    /// Legacy single-layer opacity field (read for backward compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) opacity: Option<f32>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2MixParams {
    pub(crate) factor: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2DepthOfFieldParams {
    #[serde(default = "default_dof_bokeh")]
    pub(crate) bokeh: String,
    #[serde(default = "default_dof_focus")]
    pub(crate) focus: f32,
    #[serde(default)]
    pub(crate) range: f32,
    #[serde(default = "default_dof_size")]
    pub(crate) size: f32,
    /// Missing means the blur cap follows `size`, which is how older files were rendered.
    #[serde(default)]
    pub(crate) max_size: Option<f32>,
    #[serde(default)]
    pub(crate) catseye: f32,
    #[serde(default)]
    pub(crate) astigmatism: f32,
    #[serde(default)]
    pub(crate) barndoors: f32,
    #[serde(default)]
    pub(crate) axial: f32,
    #[serde(default = "default_axial_colors")]
    pub(crate) axial_colors: String,
    #[serde(default)]
    pub(crate) eclipsed: bool,
    #[serde(default = "default_dof_blades")]
    pub(crate) blades: u8,
    #[serde(default)]
    pub(crate) bokeh_rotation: f32,
    #[serde(default)]
    pub(crate) bokeh_roundness: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2NoiseParams {
    pub(crate) dimension: String,
    pub(crate) z: f32,
    pub(crate) kind: String,
    pub(crate) fractal: String,
    pub(crate) seed: u32,
    pub(crate) scale: f32,
    pub(crate) offset_x: f32,
    pub(crate) offset_y: f32,
    pub(crate) tileable: bool,
    pub(crate) octaves: u8,
    pub(crate) lacunarity: f32,
    pub(crate) persistence: f32,
    pub(crate) metric: String,
    pub(crate) worley_feature: String,
    pub(crate) jitter: f32,
    pub(crate) warp_strength: f32,
    pub(crate) warp_scale: f32,
    pub(crate) contrast: f32,
    pub(crate) brightness: f32,
    pub(crate) invert: bool,
    pub(crate) color_mode: String,
    pub(crate) color_a: [u8; 4],
    pub(crate) color_b: [u8; 4],
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2TransformParams {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) rotation: f32,
    pub(crate) scale: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2TileParams {
    pub(crate) size_mode: String,
    pub(crate) columns: u32,
    pub(crate) rows: u32,
    pub(crate) mirror_x: bool,
    pub(crate) mirror_y: bool,
    pub(crate) offset_x: f32,
    pub(crate) offset_y: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2VectorParams {
    pub(crate) mode: String,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2BooleanParams {
    #[serde(default)]
    pub(crate) value: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2LogicParams {
    pub(crate) op: String,
    pub(crate) a: bool,
    pub(crate) b: bool,
}

fn default_compare_data_type() -> String {
    CompareDataType::Number.as_str().to_string()
}
fn default_compare_op() -> String {
    CompareOp::GreaterThan.as_str().to_string()
}
fn default_compare_vec_mode() -> String {
    CompareVecMode::ElementWise.as_str().to_string()
}
fn default_compare_epsilon() -> f32 {
    DEFAULT_COMPARE_EPSILON
}
fn default_color_white() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
fn default_color_black() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2CompareParams {
    #[serde(default = "default_compare_data_type")]
    pub(crate) data_type: String,
    #[serde(default = "default_compare_op")]
    pub(crate) op: String,
    #[serde(default = "default_compare_vec_mode")]
    pub(crate) vec_mode: String,
    #[serde(default = "default_compare_epsilon")]
    pub(crate) epsilon: f32,
    #[serde(default)]
    pub(crate) a_num: f32,
    #[serde(default)]
    pub(crate) b_num: f32,
    #[serde(default)]
    pub(crate) a_vec: [f32; 2],
    #[serde(default)]
    pub(crate) b_vec: [f32; 2],
    #[serde(default = "default_color_white")]
    pub(crate) a_color: [f32; 4],
    #[serde(default = "default_color_black")]
    pub(crate) b_color: [f32; 4],
    #[serde(default)]
    pub(crate) a_text: String,
    #[serde(default)]
    pub(crate) b_text: String,
}

fn default_if_else_type() -> String {
    SocketType::Image.as_str().to_string()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2IfElseParams {
    #[serde(default = "default_if_else_type")]
    pub(crate) data_type: String,
    #[serde(default)]
    pub(crate) condition: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) true_value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) false_value: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2CreateOutlineParams {
    #[serde(default = "default_true")]
    pub(crate) split_by_color: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2FillStrokeParams {
    pub(crate) fill_r: f32,
    pub(crate) fill_g: f32,
    pub(crate) fill_b: f32,
    pub(crate) fill_a: f32,
    #[serde(default = "default_true")]
    pub(crate) fill_on: bool,
    pub(crate) stroke_r: f32,
    pub(crate) stroke_g: f32,
    pub(crate) stroke_b: f32,
    pub(crate) stroke_a: f32,
    pub(crate) stroke_width: f32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct V2RasterizeParams {
    #[serde(default = "default_raster_scale", deserialize_with = "de_raster_scale")]
    pub(crate) scale: f32,
}

fn default_raster_scale() -> f32 {
    RASTER_SCALE_DEFAULT
}

fn de_raster_scale<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let parsed = match value {
        serde_json::Value::Number(number) => number.as_f64().map(|value| value as f32),
        serde_json::Value::String(text) => text
            .trim()
            .trim_start_matches(['x', 'X'])
            .parse::<f32>()
            .ok(),
        _ => None,
    };
    Ok(sanitize_raster_scale(
        parsed.unwrap_or(RASTER_SCALE_DEFAULT),
    ))
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_default_resize_fit(fit: &str) -> bool {
    fit.is_empty() || fit == "pixels"
}

fn default_resize_scale() -> f32 {
    100.0
}

fn is_default_resize_scale(scale: &f32) -> bool {
    (*scale - 100.0).abs() < f32::EPSILON
}

fn default_resize_long_edge() -> u32 {
    1920
}

fn is_default_resize_long_edge(edge: &u32) -> bool {
    *edge == 1920
}

fn default_dof_bokeh() -> String {
    BokehShape::Circle.as_str().to_string()
}

fn default_dof_focus() -> f32 {
    0.5
}

fn default_dof_size() -> f32 {
    16.0
}

fn default_dof_blades() -> u8 {
    5
}

fn default_axial_colors() -> String {
    AxialFringe::RedBlue.as_str().to_string()
}

fn default_blend_mode_str() -> String {
    BlendMode::Normal.as_str().to_string()
}

fn default_blend_opacity() -> f32 {
    100.0
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn default_node_content_scale() -> f32 {
    1.0
}

fn is_approx_one(value: &f32) -> bool {
    (*value - 1.0).abs() <= 1.0e-4
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct V2Node {
    pub(crate) id: String,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    pub(crate) position: [f32; 2],
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) height: Option<f32>,
    #[serde(
        default = "default_node_content_scale",
        skip_serializing_if = "is_approx_one"
    )]
    pub(crate) content_scale: f32,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub(crate) width_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) height_locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) frame_locked: bool,
    pub(crate) params: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<V2OutputSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preview_cache: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) meta: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct V2Wire {
    pub(crate) id: String,
    pub(crate) from: String,
    pub(crate) to: String,
}

#[derive(Debug)]
#[cfg(test)]
pub(crate) struct V2SnapshotData {
    pub(crate) manifest: V2Manifest,
    pub(crate) canvas: V2Canvas,
    pub(crate) objects: Vec<V2Object>,
    pub(crate) nodes: Vec<V2Node>,
    pub(crate) wires: Vec<V2Wire>,
    pub(crate) assets: Vec<(String, Arc<[u8]>)>,
    pub(crate) extra_entries: Vec<(String, Arc<[u8]>)>,
}

pub(crate) fn asset_extension(bytes: &[u8]) -> &'static str {
    if let Some(ext) = crate::image_format::detect_image_asset_extension(bytes) {
        ext
    } else if is_svg_bytes(bytes) {
        "svg"
    } else {
        "bin"
    }
}

fn is_svg_bytes(bytes: &[u8]) -> bool {
    let trimmed = std::str::from_utf8(bytes)
        .ok()
        .map(|s| s.trim_start_matches('\u{feff}').trim_start());
    let Some(text) = trimmed else {
        return false;
    };
    let lower = text.get(..512).unwrap_or(text).to_ascii_lowercase();
    lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg"))
}

#[cfg(test)]
pub(crate) fn v2_asset_filename(id: AssetId, bytes: &[u8]) -> String {
    format!("{id}.{}", asset_extension(bytes))
}

pub(crate) fn parse_v2_asset_filename_pub(filename: &str) -> Result<AssetId, IoError> {
    parse_v2_asset_filename(filename)
}

fn parse_v2_asset_filename(filename: &str) -> Result<AssetId, IoError> {
    if filename.contains('/') || filename.contains('\\') {
        return Err(IoError::Invalid("bad asset name"));
    }
    let Some((hex, ext)) = filename.split_once('.') else {
        return Err(IoError::Invalid("bad asset name"));
    };
    if ext.is_empty() || ext.len() > 8 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(IoError::Invalid("bad asset name"));
    }
    parse_asset_name(hex)
}

pub(crate) fn node_to_serde_parts(
    node: &NodePayload,
) -> (String, bool, serde_json::Value, Option<V2OutputSettings>) {
    let mut kind = node.kind().as_str().to_string();
    let (params, output) = match &node.params {
        NodeParams::Invert { amount } => (
            serde_json::to_value(V2InvertParams { amount: *amount }).expect("serialize invert"),
            None,
        ),
        NodeParams::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => (
            serde_json::to_value(V2LevelsParams {
                in_black: *in_black,
                in_white: *in_white,
                gamma: *gamma,
                out_black: *out_black,
                out_white: *out_white,
            })
            .expect("serialize levels"),
            None,
        ),
        NodeParams::ImageOutput(settings) => {
            let preview = match settings.preview {
                PreviewResolution::Percent(value) => V2PreviewSettings::Percent { value },
                PreviewResolution::LongEdge(px) => V2PreviewSettings::LongEdge { px },
            };
            (
                serde_json::json!({}),
                Some(V2OutputSettings {
                    auto: V2AutoSettings {
                        enabled: settings.auto_enabled,
                        delay_ms: settings.auto_delay_ms,
                    },
                    preview,
                    format: Some(settings.format.as_str().to_string()),
                    auto_save: V2AutoSaveSettings {
                        enabled: settings.auto_save_enabled,
                        path: settings.auto_save_path.clone(),
                    },
                    file_name: settings.file_name.clone(),
                }),
            )
        }
        NodeParams::Value { value } => (
            serde_json::to_value(V2ValueParams { value: *value }).expect("serialize value"),
            None,
        ),
        NodeParams::Math { op, a, b, c, clamp } => (
            serde_json::to_value(V2MathParams {
                op: op.as_str().to_string(),
                a: *a,
                b: *b,
                c: *c,
                clamp: *clamp,
            })
            .expect("serialize math"),
            None,
        ),
        NodeParams::VectorMath {
            op,
            space,
            a,
            b,
            c,
            scale,
        } => (
            serde_json::to_value(V2VectorMathParams {
                op: op.as_str().to_string(),
                space: space.as_str().to_string(),
                a: *a,
                b: *b,
                c: *c,
                scale: *scale,
            })
            .expect("serialize vector_math"),
            None,
        ),
        NodeParams::MapRange {
            interpolation,
            clamp,
            value,
            from_min,
            from_max,
            to_min,
            to_max,
            steps,
        } => (
            serde_json::to_value(V2MapRangeParams {
                interpolation: interpolation.as_str().to_string(),
                clamp: *clamp,
                value: *value,
                from_min: *from_min,
                from_max: *from_max,
                to_min: *to_min,
                to_max: *to_max,
                steps: *steps,
            })
            .expect("serialize map_range"),
            None,
        ),
        NodeParams::Clamp {
            mode,
            value,
            min,
            max,
        } => (
            serde_json::to_value(V2ClampParams {
                mode: mode.as_str().to_string(),
                value: *value,
                min: *min,
                max: *max,
            })
            .expect("serialize clamp"),
            None,
        ),
        NodeParams::Output
        | NodeParams::Sum
        | NodeParams::Reroute
        | NodeParams::GroupInput
        | NodeParams::GroupOutput => (serde_json::json!({}), None),
        NodeParams::NodeGroup(data) => {
            let num_def = GroupPortNumberConfig::default();
            (
                serde_json::to_value(V2GroupParams {
                    next_index: data.next_index,
                    ports: data
                        .ports
                        .iter()
                        .map(|port| {
                            let is_num_or_vec =
                                matches!(port.ty, SocketType::Number | SocketType::Vec2)
                                    && port.dir == SocketDir::In;
                            V2GroupPort {
                                key: port.key.as_str().to_string(),
                                label: port.label.clone(),
                                ty: port.ty.as_str().to_string(),
                                dir: port.dir.as_str().to_string(),
                                member: port.member_key.clone(),
                                socket: if port.member_key.is_empty() {
                                    String::new()
                                } else {
                                    port.socket.as_str().to_string()
                                },
                                description: port.description.clone(),
                                default_value: if port.dir == SocketDir::In {
                                    group_port_value_to_v2(&port.default_value)
                                } else {
                                    None
                                },
                                min: (is_num_or_vec
                                    && (port.number.min - num_def.min).abs() > 1e-4)
                                    .then_some(port.number.min),
                                max: (is_num_or_vec
                                    && (port.number.max - num_def.max).abs() > 1e-4)
                                    .then_some(port.number.max),
                                step: (is_num_or_vec
                                    && (port.number.step - num_def.step).abs() > 1e-4)
                                    .then_some(port.number.step),
                                precision: (port.ty == SocketType::Number
                                    && port.dir == SocketDir::In
                                    && port.number.precision != num_def.precision)
                                    .then_some(port.number.precision),
                                unit: if port.ty == SocketType::Number && port.dir == SocketDir::In
                                {
                                    port.number.unit.clone()
                                } else {
                                    String::new()
                                },
                                slider: port.ty == SocketType::Number
                                    && port.dir == SocketDir::In
                                    && port.number.slider,
                                integer: port.ty == SocketType::Number
                                    && port.dir == SocketDir::In
                                    && port.number.integer,
                                mask: port.ty == SocketType::Number
                                    && port.dir == SocketDir::In
                                    && port.number.mask,
                            }
                        })
                        .collect(),
                })
                .expect("serialize node_group"),
                None,
            )
        }
        NodeParams::ImageInput { source } => (
            serde_json::to_value(V2SourceParams {
                source: source.clone(),
            })
            .expect("serialize image_input"),
            None,
        ),
        NodeParams::Blank {
            width,
            height,
            unit,
            ppi,
            background,
            r,
            g,
            b,
            gradient,
        } => (
            serde_json::to_value(V2BlankParams {
                width: *width,
                height: *height,
                unit: unit.as_str().to_string(),
                ppi: *ppi,
                background: background.as_str().to_string(),
                r: *r,
                g: *g,
                b: *b,
                gradient: blank_gradient_to_v2(gradient),
            })
            .expect("serialize blank"),
            None,
        ),
        NodeParams::Color {
            r,
            g,
            b,
            a,
            is_gradient,
            gradient,
        } => (
            serde_json::to_value(V2ColorParams {
                r: *r,
                g: *g,
                b: *b,
                a: *a,
                is_gradient: *is_gradient,
                gradient: Some(blank_gradient_to_v2(gradient)),
            })
            .expect("serialize color"),
            None,
        ),
        NodeParams::ColorRamp(ramp) => (
            serde_json::to_value(V2ColorRampParams {
                color_mode: ramp.color_mode.as_str().to_string(),
                interpolation: ramp.interpolation.as_str().to_string(),
                hue_interpolation: ramp.hue_interpolation.as_str().to_string(),
                factor: ramp.factor,
                stops: ramp
                    .stops
                    .iter()
                    .map(|s| V2ColorRampStop {
                        position: s.position,
                        r: s.r,
                        g: s.g,
                        b: s.b,
                        a: s.a,
                    })
                    .collect(),
            })
            .expect("serialize color_ramp"),
            None,
        ),
        NodeParams::Channels {
            mode,
            custom_channels,
        } => (
            serde_json::to_value(V2ChannelsParams {
                mode: mode.as_str().to_string(),
                custom_channels: custom_channels.clone(),
            })
            .expect("serialize channels"),
            None,
        ),
        NodeParams::Hsl {
            hue,
            saturation,
            lightness,
        } => (
            serde_json::to_value(V2HslParams {
                hue: *hue,
                saturation: *saturation,
                lightness: *lightness,
            })
            .expect("serialize hsl"),
            None,
        ),
        NodeParams::Threshold { threshold } => (
            serde_json::to_value(V2ThresholdParams {
                threshold: *threshold,
            })
            .expect("serialize threshold"),
            None,
        ),
        NodeParams::ChromaKey {
            key_r,
            key_g,
            key_b,
            similarity,
            smoothness,
            spill,
            clip_black,
            clip_white,
            choke,
            feather,
            invert_matte,
        } => (
            serde_json::to_value(V2ChromaKeyParams {
                key_r: *key_r,
                key_g: *key_g,
                key_b: *key_b,
                similarity: *similarity,
                smoothness: *smoothness,
                spill: *spill,
                clip_black: *clip_black,
                clip_white: *clip_white,
                choke: *choke,
                feather: *feather,
                invert_matte: *invert_matte,
            })
            .expect("serialize chroma_key"),
            None,
        ),
        NodeParams::Filters { filter, radius } => (
            serde_json::to_value(V2FilterParams {
                filter: filter.as_str().to_string(),
                radius: *radius,
            })
            .expect("serialize filters"),
            None,
        ),
        NodeParams::ResizeImage {
            filter,
            fit,
            width,
            height,
            scale,
            long_edge,
            lock_ratio,
        } => (
            serde_json::to_value(V2ResizeParams {
                filter: filter.as_str().to_string(),
                width: *width,
                height: *height,
                lock_ratio: *lock_ratio,
                fit: fit.as_str().to_string(),
                scale: *scale,
                long_edge: *long_edge,
            })
            .expect("serialize resize_image"),
            None,
        ),
        NodeParams::BlendingEffect { layers } => (
            serde_json::to_value(V2BlendParams {
                layers: Some(
                    layers
                        .iter()
                        .map(|layer| V2BlendLayer {
                            name: layer.name.clone(),
                            mode: layer.mode.as_str().to_string(),
                            opacity: layer.opacity,
                            visible: layer.visible,
                            collapsed: layer.collapsed,
                        })
                        .collect(),
                ),
                mode: None,
                opacity: None,
            })
            .expect("serialize blending_effect"),
            None,
        ),
        NodeParams::Mix { factor } => (
            serde_json::to_value(V2MixParams { factor: *factor }).expect("serialize mix"),
            None,
        ),
        NodeParams::DepthOfField {
            bokeh,
            blades,
            bokeh_rotation,
            bokeh_roundness,
            focus,
            range,
            size,
            max_size,
            lens,
        } => (
            serde_json::to_value(V2DepthOfFieldParams {
                bokeh: bokeh.as_str().to_string(),
                focus: *focus,
                range: *range,
                size: *size,
                max_size: *max_size,
                catseye: lens.catseye,
                astigmatism: lens.astigmatism,
                barndoors: lens.barndoors,
                axial: lens.axial,
                axial_colors: lens.axial_colors.as_str().to_string(),
                eclipsed: lens.eclipsed,
                blades: *blades,
                bokeh_rotation: *bokeh_rotation,
                bokeh_roundness: *bokeh_roundness,
            })
            .expect("serialize depth_of_field"),
            None,
        ),
        NodeParams::Noise(noise) => (
            serde_json::to_value(V2NoiseParams {
                dimension: noise.dimension.as_str().to_string(),
                z: noise.z,
                kind: noise.kind.as_str().to_string(),
                fractal: noise.fractal.as_str().to_string(),
                seed: noise.seed,
                scale: noise.scale,
                offset_x: noise.offset_x,
                offset_y: noise.offset_y,
                tileable: noise.tileable,
                octaves: noise.octaves,
                lacunarity: noise.lacunarity,
                persistence: noise.persistence,
                metric: noise.metric.as_str().to_string(),
                worley_feature: noise.worley_feature.as_str().to_string(),
                jitter: noise.jitter,
                warp_strength: noise.warp_strength,
                warp_scale: noise.warp_scale,
                contrast: noise.contrast,
                brightness: noise.brightness,
                invert: noise.invert,
                color_mode: noise.color_mode.as_str().to_string(),
                color_a: noise.color_a,
                color_b: noise.color_b,
                width: noise.width,
                height: noise.height,
            })
            .expect("serialize noise"),
            None,
        ),
        NodeParams::Transform {
            x,
            y,
            rotation,
            scale,
        } => (
            serde_json::to_value(V2TransformParams {
                x: *x,
                y: *y,
                rotation: *rotation,
                scale: *scale,
            })
            .expect("serialize transform"),
            None,
        ),
        NodeParams::Tile {
            size_mode,
            columns,
            rows,
            mirror_x,
            mirror_y,
            offset_x,
            offset_y,
        } => (
            serde_json::to_value(V2TileParams {
                size_mode: size_mode.as_str().to_string(),
                columns: *columns,
                rows: *rows,
                mirror_x: *mirror_x,
                mirror_y: *mirror_y,
                offset_x: *offset_x,
                offset_y: *offset_y,
            })
            .expect("serialize tile"),
            None,
        ),
        NodeParams::VectorXy { mode, x, y } => (
            serde_json::to_value(V2VectorParams {
                mode: mode.as_str().to_string(),
                x: *x,
                y: *y,
            })
            .expect("serialize vector_xy"),
            None,
        ),
        NodeParams::Boolean { value } => (
            serde_json::to_value(V2BooleanParams { value: *value }).expect("serialize boolean"),
            None,
        ),
        NodeParams::Logic { op, a, b } => (
            serde_json::to_value(V2LogicParams {
                op: op.as_str().to_string(),
                a: *a,
                b: *b,
            })
            .expect("serialize logic"),
            None,
        ),
        NodeParams::Compare {
            data_type,
            op,
            vec_mode,
            epsilon,
            a_num,
            b_num,
            a_vec,
            b_vec,
            a_color,
            b_color,
            a_text,
            b_text,
        } => (
            serde_json::to_value(V2CompareParams {
                data_type: data_type.as_str().to_string(),
                op: op.as_str().to_string(),
                vec_mode: vec_mode.as_str().to_string(),
                epsilon: *epsilon,
                a_num: *a_num,
                b_num: *b_num,
                a_vec: *a_vec,
                b_vec: *b_vec,
                a_color: *a_color,
                b_color: *b_color,
                a_text: a_text.clone(),
                b_text: b_text.clone(),
            })
            .expect("serialize compare"),
            None,
        ),
        NodeParams::IfElse {
            data_type,
            condition,
            true_value,
            false_value,
        } => (
            serde_json::to_value(V2IfElseParams {
                data_type: data_type.as_str().to_string(),
                condition: *condition,
                true_value: group_port_value_to_v2(true_value),
                false_value: group_port_value_to_v2(false_value),
            })
            .expect("serialize if_else"),
            None,
        ),
        NodeParams::CreateOutline { split_by_color } => (
            serde_json::to_value(V2CreateOutlineParams {
                split_by_color: *split_by_color,
            })
            .expect("serialize create_outline"),
            None,
        ),
        NodeParams::FillStroke {
            fill_r,
            fill_g,
            fill_b,
            fill_a,
            fill_on,
            stroke_r,
            stroke_g,
            stroke_b,
            stroke_a,
            stroke_width,
        } => (
            serde_json::to_value(V2FillStrokeParams {
                fill_r: *fill_r,
                fill_g: *fill_g,
                fill_b: *fill_b,
                fill_a: *fill_a,
                fill_on: *fill_on,
                stroke_r: *stroke_r,
                stroke_g: *stroke_g,
                stroke_b: *stroke_b,
                stroke_a: *stroke_a,
                stroke_width: *stroke_width,
            })
            .expect("serialize fill_stroke"),
            None,
        ),
        NodeParams::Rasterize { scale } => (
            serde_json::to_value(V2RasterizeParams {
                scale: sanitize_raster_scale(*scale),
            })
            .expect("serialize rasterize"),
            None,
        ),
        NodeParams::Custom(custom) => {
            kind = if custom.type_id.starts_with("plugin:") {
                custom.type_id.clone()
            } else {
                format!("plugin:{}", custom.type_id)
            };
            (
                serde_json::to_value(custom).expect("serialize custom node"),
                None,
            )
        }
    };
    (kind, node.collapsed, params, output)
}

pub(crate) fn node_from_serde_parts(
    kind_str: &str,
    collapsed: bool,
    params_val: serde_json::Value,
    output: Option<V2OutputSettings>,
) -> Result<NodePayload, IoError> {
    let Some(kind) = NodeKind::parse(kind_str) else {
        let custom = parse_custom_node_fallback(kind_str, params_val);
        return Ok(NodePayload::from_params(
            NodeParams::Custom(custom),
            collapsed,
        ));
    };
    if !matches!(kind, NodeKind::ImageOutput) && output.is_some() {
        return Err(IoError::Invalid(
            "unexpected output settings on non-sink node",
        ));
    }
    let params = match kind {
        NodeKind::Invert => {
            let p: V2InvertParams = serde_json::from_value(params_val)?;
            NodeParams::Invert { amount: p.amount }
        }
        NodeKind::Levels => {
            let p: V2LevelsParams = serde_json::from_value(params_val)?;
            NodeParams::Levels {
                in_black: p.in_black,
                in_white: p.in_white,
                gamma: p.gamma,
                out_black: p.out_black,
                out_white: p.out_white,
            }
        }
        NodeKind::ImageOutput => {
            let _: V2EmptyParams = serde_json::from_value(params_val)?;
            let out = output.ok_or(IoError::Invalid("missing output settings on image_output"))?;
            let preview = match out.preview {
                V2PreviewSettings::Percent { value } => PreviewResolution::Percent(value),
                V2PreviewSettings::LongEdge { px } => PreviewResolution::LongEdge(px),
            };
            let format = match out.format.as_deref() {
                Some(raw) => crate::data::OutputImageFormat::parse(raw)
                    .ok_or(IoError::Invalid("unknown output image format"))?,
                None => out
                    .auto_save
                    .path
                    .as_deref()
                    .and_then(|p| {
                        crate::data::OutputImageFormat::from_path(std::path::Path::new(p))
                    })
                    .unwrap_or_default(),
            };
            NodeParams::ImageOutput(OutputSettings {
                auto_enabled: out.auto.enabled,
                auto_delay_ms: out.auto.delay_ms,
                preview,
                format,
                auto_save_enabled: out.auto_save.enabled,
                auto_save_path: out.auto_save.path,
                file_name: out.file_name,
            })
        }
        NodeKind::Value => {
            let p: V2ValueParams = serde_json::from_value(params_val)?;
            NodeParams::Value { value: p.value }
        }
        NodeKind::Math => {
            let p: V2MathParams = serde_json::from_value(params_val)?;
            let op = MathOp::parse(&p.op).ok_or(IoError::Invalid("unknown math op"))?;
            NodeParams::Math {
                op,
                a: p.a,
                b: p.b,
                c: p.c,
                clamp: p.clamp,
            }
        }
        NodeKind::VectorMath => {
            let p: V2VectorMathParams = serde_json::from_value(params_val)?;
            let op =
                VectorMathOp::parse(&p.op).ok_or(IoError::Invalid("unknown vector math op"))?;
            let space =
                VectorSpace::parse(&p.space).ok_or(IoError::Invalid("unknown vector space"))?;
            NodeParams::VectorMath {
                op,
                space,
                a: p.a,
                b: p.b,
                c: p.c,
                scale: p.scale,
            }
        }
        NodeKind::MapRange => {
            let p: V2MapRangeParams = serde_json::from_value(params_val)?;
            let interpolation = MapRangeInterpolation::parse(&p.interpolation)
                .ok_or(IoError::Invalid("unknown map range interpolation"))?;
            NodeParams::MapRange {
                interpolation,
                clamp: p.clamp,
                value: p.value,
                from_min: p.from_min,
                from_max: p.from_max,
                to_min: p.to_min,
                to_max: p.to_max,
                steps: p.steps,
            }
        }
        NodeKind::Clamp => {
            let p: V2ClampParams = serde_json::from_value(params_val)?;
            let mode = ClampMode::parse(&p.mode).ok_or(IoError::Invalid("unknown clamp mode"))?;
            NodeParams::Clamp {
                mode,
                value: p.value,
                min: p.min,
                max: p.max,
            }
        }
        NodeKind::Output => {
            let _: V2EmptyParams = serde_json::from_value(params_val)?;
            NodeParams::Output
        }
        NodeKind::ImageInput => {
            let p: V2SourceParams = serde_json::from_value(params_val)?;
            NodeParams::ImageInput { source: p.source }
        }
        NodeKind::Blank => {
            let p: V2BlankParams = serde_json::from_value(params_val)?;
            let unit = BlankUnit::parse(&p.unit).ok_or(IoError::Invalid("unknown blank unit"))?;
            let background = BlankBackground::parse(&p.background)
                .ok_or(IoError::Invalid("unknown blank background"))?;
            NodeParams::Blank {
                width: p.width,
                height: p.height,
                unit,
                ppi: p.ppi,
                background,
                r: p.r,
                g: p.g,
                b: p.b,
                gradient: blank_gradient_from_v2(p.gradient),
            }
        }
        NodeKind::Color => {
            let p: V2ColorParams = serde_json::from_value(params_val)?;
            let mut params = NodeParams::Color {
                r: p.r,
                g: p.g,
                b: p.b,
                a: p.a,
                is_gradient: p.is_gradient,
                gradient: p.gradient.map(blank_gradient_from_v2).unwrap_or_default(),
            };
            params.sanitize();
            params
        }
        NodeKind::ColorRamp => {
            let p: V2ColorRampParams = serde_json::from_value(params_val)?;
            let color_mode = ColorRampColorMode::parse(&p.color_mode)
                .ok_or(IoError::Invalid("unknown color ramp color_mode"))?;
            let interpolation = ColorRampInterpolation::parse(&p.interpolation)
                .ok_or(IoError::Invalid("unknown color ramp interpolation"))?;
            let hue_interpolation = ColorRampHueInterpolation::parse(&p.hue_interpolation)
                .ok_or(IoError::Invalid("unknown color ramp hue_interpolation"))?;
            let mut ramp = ColorRampParams {
                color_mode,
                interpolation,
                hue_interpolation,
                factor: p.factor,
                stops: p
                    .stops
                    .into_iter()
                    .map(|s| ColorRampStop::new(s.position, s.r, s.g, s.b, s.a))
                    .collect(),
            };
            ramp.sanitize();
            NodeParams::ColorRamp(ramp)
        }
        NodeKind::Channels => {
            let p: V2ChannelsParams = serde_json::from_value(params_val)?;
            let mode =
                ChannelMode::parse(&p.mode).ok_or(IoError::Invalid("unknown channel mode"))?;
            NodeParams::Channels {
                mode,
                custom_channels: p.custom_channels,
            }
        }
        NodeKind::Hsl => {
            let p: V2HslParams = serde_json::from_value(params_val)?;
            NodeParams::Hsl {
                hue: p.hue,
                saturation: p.saturation,
                lightness: p.lightness,
            }
        }
        NodeKind::Threshold => {
            let p: V2ThresholdParams = serde_json::from_value(params_val)?;
            NodeParams::Threshold {
                threshold: p.threshold,
            }
        }
        NodeKind::ChromaKey => {
            let p: V2ChromaKeyParams = serde_json::from_value(params_val)?;
            NodeParams::ChromaKey {
                key_r: p.key_r,
                key_g: p.key_g,
                key_b: p.key_b,
                similarity: p.similarity,
                smoothness: p.smoothness,
                spill: p.spill,
                clip_black: p.clip_black,
                clip_white: p.clip_white,
                choke: p.choke,
                feather: p.feather,
                invert_matte: p.invert_matte,
            }
        }
        NodeKind::Filters => {
            let p: V2FilterParams = serde_json::from_value(params_val)?;
            let filter =
                FilterMode::parse(&p.filter).ok_or(IoError::Invalid("unknown filter mode"))?;
            NodeParams::Filters {
                filter,
                radius: p.radius,
            }
        }
        NodeKind::ResizeImage => {
            let p: V2ResizeParams = serde_json::from_value(params_val)?;
            let filter =
                ResizeFilter::parse(&p.filter).ok_or(IoError::Invalid("unknown resize filter"))?;
            NodeParams::ResizeImage {
                filter,
                fit: ResizeFit::parse(&p.fit).ok_or(IoError::Invalid("unknown resize fit"))?,
                width: p.width,
                height: p.height,
                scale: p.scale,
                long_edge: p.long_edge,
                lock_ratio: p.lock_ratio,
            }
        }
        NodeKind::BlendingEffect => {
            let p: V2BlendParams = serde_json::from_value(params_val)?;
            let mut layers = if let Some(raw_layers) = p.layers
                && !raw_layers.is_empty()
            {
                let mut out = Vec::with_capacity(raw_layers.len());
                for layer in raw_layers {
                    let mode = BlendMode::parse(&layer.mode)
                        .ok_or(IoError::Invalid("unknown blend mode"))?;
                    out.push(BlendLayer {
                        name: layer.name,
                        mode,
                        opacity: layer.opacity,
                        visible: layer.visible,
                        collapsed: layer.collapsed,
                    });
                }
                let target_idx = usize::from(out.len() > 1);
                if let Some(m) = p.mode.as_deref()
                    && let Some(slot) = out.get_mut(target_idx)
                {
                    slot.mode =
                        BlendMode::parse(m).ok_or(IoError::Invalid("unknown blend mode"))?;
                }
                if let Some(op) = p.opacity
                    && let Some(slot) = out.get_mut(target_idx)
                {
                    slot.opacity = op;
                }
                out
            } else {
                let mode = match p.mode.as_deref() {
                    Some(m) => BlendMode::parse(m).ok_or(IoError::Invalid("unknown blend mode"))?,
                    None => BlendMode::Normal,
                };
                let opacity = p.opacity.unwrap_or(100.0);
                vec![
                    BlendLayer::new(default_blend_layer_name(0)),
                    BlendLayer {
                        name: default_blend_layer_name(1),
                        mode,
                        opacity,
                        visible: true,
                        collapsed: false,
                    },
                ]
            };
            if layers.is_empty() {
                layers.push(BlendLayer::default());
            }
            NodeParams::BlendingEffect { layers }
        }
        NodeKind::Mix => {
            let p: V2MixParams = serde_json::from_value(params_val)?;
            NodeParams::Mix { factor: p.factor }
        }
        NodeKind::DepthOfField => {
            let p: V2DepthOfFieldParams = serde_json::from_value(params_val)?;
            let bokeh =
                BokehShape::parse(&p.bokeh).ok_or(IoError::Invalid("unknown bokeh shape"))?;
            let axial_colors = AxialFringe::parse(&p.axial_colors)
                .ok_or(IoError::Invalid("unknown axial color pair"))?;
            NodeParams::DepthOfField {
                bokeh,
                blades: p.blades,
                bokeh_rotation: p.bokeh_rotation,
                bokeh_roundness: p.bokeh_roundness,
                focus: p.focus,
                range: p.range,
                size: p.size,
                max_size: p.max_size,
                lens: LensEffects {
                    catseye: p.catseye,
                    astigmatism: p.astigmatism,
                    barndoors: p.barndoors,
                    axial: p.axial,
                    axial_colors,
                    eclipsed: p.eclipsed,
                },
            }
        }
        NodeKind::Noise => {
            let p: V2NoiseParams = serde_json::from_value(params_val)?;
            let dimension = NoiseDimension::parse(&p.dimension)
                .ok_or(IoError::Invalid("unknown noise dimension"))?;
            let kind =
                NoiseKind::parse(&p.kind).ok_or(IoError::Invalid("unknown noise kind"))?;
            let fractal = NoiseFractal::parse(&p.fractal)
                .ok_or(IoError::Invalid("unknown noise fractal"))?;
            let metric = NoiseMetric::parse(&p.metric)
                .ok_or(IoError::Invalid("unknown noise metric"))?;
            let worley_feature = WorleyFeature::parse(&p.worley_feature)
                .ok_or(IoError::Invalid("unknown noise worley feature"))?;
            let color_mode = NoiseColorMode::parse(&p.color_mode)
                .ok_or(IoError::Invalid("unknown noise color mode"))?;
            NodeParams::Noise(NoiseParams {
                dimension,
                z: p.z,
                kind,
                fractal,
                seed: p.seed,
                scale: p.scale,
                offset_x: p.offset_x,
                offset_y: p.offset_y,
                tileable: p.tileable,
                octaves: p.octaves,
                lacunarity: p.lacunarity,
                persistence: p.persistence,
                metric,
                worley_feature,
                jitter: p.jitter,
                warp_strength: p.warp_strength,
                warp_scale: p.warp_scale,
                contrast: p.contrast,
                brightness: p.brightness,
                invert: p.invert,
                color_mode,
                color_a: p.color_a,
                color_b: p.color_b,
                width: p.width,
                height: p.height,
            })
        }
        NodeKind::Transform => {
            let p: V2TransformParams = serde_json::from_value(params_val)?;
            NodeParams::Transform {
                x: p.x,
                y: p.y,
                rotation: p.rotation,
                scale: p.scale,
            }
        }
        NodeKind::Tile => {
            let p: V2TileParams = serde_json::from_value(params_val)?;
            let size_mode = TileSizeMode::parse(&p.size_mode)
                .ok_or(IoError::Invalid("unknown tile size mode"))?;
            NodeParams::Tile {
                size_mode,
                columns: p.columns,
                rows: p.rows,
                mirror_x: p.mirror_x,
                mirror_y: p.mirror_y,
                offset_x: p.offset_x,
                offset_y: p.offset_y,
            }
        }
        NodeKind::VectorXy => {
            let p: V2VectorParams = serde_json::from_value(params_val)?;
            let mode =
                VectorXyMode::parse(&p.mode).ok_or(IoError::Invalid("unknown vector_xy mode"))?;
            NodeParams::VectorXy {
                mode,
                x: p.x,
                y: p.y,
            }
        }
        NodeKind::Sum => {
            let _: V2EmptyParams = serde_json::from_value(params_val)?;
            NodeParams::Sum
        }
        NodeKind::Reroute => {
            let _: V2EmptyParams = serde_json::from_value(params_val).unwrap_or(V2EmptyParams {});
            NodeParams::Reroute
        }
        NodeKind::GroupInput => {
            let _: V2EmptyParams = serde_json::from_value(params_val).unwrap_or(V2EmptyParams {});
            NodeParams::GroupInput
        }
        NodeKind::GroupOutput => {
            let _: V2EmptyParams = serde_json::from_value(params_val).unwrap_or(V2EmptyParams {});
            NodeParams::GroupOutput
        }
        NodeKind::Boolean => {
            let p: V2BooleanParams = serde_json::from_value(params_val)?;
            NodeParams::Boolean { value: p.value }
        }
        NodeKind::Logic => {
            let p: V2LogicParams = serde_json::from_value(params_val)?;
            let op = LogicOp::parse(&p.op).ok_or(IoError::Invalid("unknown logic op"))?;
            NodeParams::Logic { op, a: p.a, b: p.b }
        }
        NodeKind::Compare => {
            let p: V2CompareParams = serde_json::from_value(params_val)?;
            let data_type = CompareDataType::parse(&p.data_type)
                .ok_or(IoError::Invalid("unknown compare data type"))?;
            let op = CompareOp::parse(&p.op).ok_or(IoError::Invalid("unknown compare op"))?;
            let vec_mode = CompareVecMode::parse(&p.vec_mode)
                .ok_or(IoError::Invalid("unknown compare vec mode"))?;
            NodeParams::Compare {
                data_type,
                op,
                vec_mode,
                epsilon: sanitize_compare_epsilon(p.epsilon),
                a_num: p.a_num,
                b_num: p.b_num,
                a_vec: p.a_vec,
                b_vec: p.b_vec,
                a_color: p.a_color,
                b_color: p.b_color,
                a_text: p.a_text,
                b_text: p.b_text,
            }
        }
        NodeKind::IfElse => {
            let p: V2IfElseParams = serde_json::from_value(params_val)?;
            let mut data_type = SocketType::parse(&p.data_type)
                .ok_or(IoError::Invalid("unknown if_else data type"))?;
            if !SocketType::ALL_USER_TYPES.contains(&data_type) {
                data_type = SocketType::Image;
            }
            let mut true_value = group_port_value_from_v2(data_type, p.true_value);
            let mut false_value = group_port_value_from_v2(data_type, p.false_value);
            crate::data::sanitize_group_port_value_for_type(data_type, &mut true_value);
            crate::data::sanitize_group_port_value_for_type(data_type, &mut false_value);
            NodeParams::IfElse {
                data_type,
                condition: p.condition,
                true_value,
                false_value,
            }
        }
        NodeKind::NodeGroup => {
            let parsed: V2GroupParams = serde_json::from_value(params_val).unwrap_or_default();
            NodeParams::NodeGroup(group_from_v2(parsed))
        }
        NodeKind::CreateOutline => {
            let p: V2CreateOutlineParams = serde_json::from_value(params_val)?;
            NodeParams::CreateOutline {
                split_by_color: p.split_by_color,
            }
        }
        NodeKind::FillStroke => {
            let p: V2FillStrokeParams = serde_json::from_value(params_val)?;
            NodeParams::FillStroke {
                fill_r: p.fill_r,
                fill_g: p.fill_g,
                fill_b: p.fill_b,
                fill_a: p.fill_a,
                fill_on: p.fill_on,
                stroke_r: p.stroke_r,
                stroke_g: p.stroke_g,
                stroke_b: p.stroke_b,
                stroke_a: p.stroke_a,
                stroke_width: p.stroke_width,
            }
        }
        NodeKind::Rasterize => {
            let p: V2RasterizeParams = serde_json::from_value(params_val)?;
            NodeParams::Rasterize {
                scale: sanitize_raster_scale(p.scale),
            }
        }
        NodeKind::Custom => NodeParams::Custom(parse_custom_node_fallback(kind_str, params_val)),
    };
    Ok(NodePayload::from_params(params, collapsed))
}

fn parse_custom_node_fallback(kind_str: &str, params_val: serde_json::Value) -> CustomNodeData {
    if let Ok(mut parsed) = serde_json::from_value::<CustomNodeData>(params_val.clone()) {
        if parsed.type_id.is_empty() {
            parsed.type_id = kind_str
                .strip_prefix("plugin:")
                .unwrap_or(kind_str)
                .to_string();
        }
        return parsed;
    }
    let type_id = kind_str
        .strip_prefix("plugin:")
        .unwrap_or(kind_str)
        .to_string();
    CustomNodeData {
        type_id,
        plugin_id: String::new(),
        plugin_name: String::new(),
        title: String::new(),
        schema_version: 1,
        sockets: Vec::new(),
        param_defs: Vec::new(),
        params: params_val,
    }
}

pub(crate) fn apply_saved_node_frame(
    node: &mut NodePayload,
    width_locked: bool,
    height_locked: bool,
    frame_locked: bool,
    width: Option<f32>,
    height: Option<f32>,
    content_scale: f32,
) {
    if let Some(width) = width {
        let min_width = node.kind().default_width();
        node.width = clamp_saved_axis(width, min_width, NodePayload::MAX_WIDTH);
        node.width_locked = true;
    } else if !width_locked {
        node.width_locked = false;
    }
    if node.kind() == NodeKind::ImageOutput
        && (height_locked || frame_locked)
        && let Some(height) = height
    {
        let min_height = NodePayload::computed_height(&node.params, node.collapsed);
        node.height = clamp_saved_axis(height, min_height, NodePayload::MAX_HEIGHT);
        node.height_locked = true;
    }
    if content_scale.is_finite() {
        node.content_scale = content_scale.clamp(
            NodePayload::MIN_CONTENT_SCALE,
            NodePayload::MAX_CONTENT_SCALE,
        );
    }
}

fn clamp_saved_axis(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        min
    }
}

pub(crate) fn rewrite_comic_node_assets_for_v2(
    node: &mut FileComicNode,
    asset_filenames: &HashMap<AssetId, String>,
) {
    match node {
        FileComicNode::Leaf { image_asset, .. } => {
            if let Some(hex) = image_asset.as_mut()
                && let Ok(id) = parse_asset_name(hex)
                && let Some(filename) = asset_filenames.get(&id)
            {
                *hex = filename.clone();
            }
        }
        FileComicNode::Cut { left, right, .. } => {
            rewrite_comic_node_assets_for_v2(left, asset_filenames);
            rewrite_comic_node_assets_for_v2(right, asset_filenames);
        }
    }
}

pub(crate) fn rewrite_comic_node_assets_from_v2(
    node: &mut FileComicNode,
    blobs_by_filename: &HashMap<String, AssetId>,
) -> Result<(), IoError> {
    match node {
        FileComicNode::Leaf { image_asset, .. } => {
            if let Some(filename) = image_asset.as_mut() {
                let id = blobs_by_filename
                    .get(filename.as_str())
                    .copied()
                    .ok_or(IoError::Invalid("missing asset"))?;
                *filename = id.to_string();
            }
            Ok(())
        }
        FileComicNode::Cut { left, right, .. } => {
            rewrite_comic_node_assets_from_v2(left, blobs_by_filename)?;
            rewrite_comic_node_assets_from_v2(right, blobs_by_filename)?;
            Ok(())
        }
    }
}

#[cfg(test)]
pub(crate) fn build_v2_snapshot(document: &Document, options: SaveOptions) -> V2SnapshotData {
    // Collect live assets and assign extensioned filenames.
    let mut live_assets = HashSet::new();
    for (obj_id, object) in document.iter_objects() {
        if let Some(payload) = document.payload(object.payload()) {
            payload.for_each_asset(&mut |id| {
                live_assets.insert(id);
            });
            if matches!(payload, Payload::Node(node) if node.kind() == NodeKind::ImageOutput)
                && let Some(preview_asset) = document.output_preview(obj_id)
            {
                live_assets.insert(preview_asset);
            }
        }
    }
    let mut assets_vec: Vec<(AssetId, String, Arc<[u8]>)> = document
        .assets()
        .iter()
        .filter(|(id, _)| live_assets.contains(id))
        .map(|(id, bytes)| (id, v2_asset_filename(id, bytes), Arc::clone(bytes)))
        .collect();
    assets_vec.sort_by_key(|(id, _, _)| id.as_bytes());
    let asset_filenames: HashMap<AssetId, String> = assets_vec
        .iter()
        .map(|(id, name, _)| (*id, name.clone()))
        .collect();
    let assets: Vec<(String, Arc<[u8]>)> = assets_vec
        .into_iter()
        .map(|(_, name, bytes)| (name, bytes))
        .collect();

    // Sort all objects in z-order back-to-front and assign readable `o1..` / `n1..` ids.
    let ordered_ids = document.stack_order();
    let mut id_map: HashMap<ObjectId, String> = HashMap::with_capacity(ordered_ids.len());
    let mut next_obj = 1usize;
    let mut next_node = 1usize;
    let mut order = Vec::with_capacity(ordered_ids.len());

    for &id in &ordered_ids {
        let Some(payload) = document.object_payload(id) else {
            continue;
        };
        let label = if matches!(payload, Payload::Node(_)) {
            let s = format!("n{next_node}");
            next_node += 1;
            s
        } else {
            let s = format!("o{next_obj}");
            next_obj += 1;
            s
        };
        id_map.insert(id, label.clone());
        order.push(label);
    }

    let mut objects = Vec::new();
    let mut nodes = Vec::new();

    for &id in &ordered_ids {
        let Some(object) = document.object(id) else {
            continue;
        };
        let Some(payload) = document.payload(object.payload()) else {
            continue;
        };
        let readable_id = id_map.get(&id).expect("mapped id").clone();
        let parent = object.parent().and_then(|p| id_map.get(&p).cloned());

        match payload {
            Payload::Node(node) => {
                let (kind, collapsed, params, output) = node_to_serde_parts(&node);
                nodes.push(V2Node {
                    id: readable_id,
                    kind,
                    name: object.name().to_string(),
                    key: object.key().to_string(),
                    parent,
                    position: [
                        object.transform().translation.x,
                        object.transform().translation.y,
                    ],
                    collapsed,
                    width: node.width_locked.then_some(node.width),
                    height: node.height_locked.then_some(node.height),
                    content_scale: node.content_scale,
                    width_locked: node.width_locked,
                    height_locked: node.height_locked,
                    frame_locked: node.height_locked,
                    params,
                    output,
                    preview_cache: if node.kind() == NodeKind::ImageOutput {
                        document
                            .output_preview(id)
                            .and_then(|aid| asset_filenames.get(&aid).cloned())
                    } else {
                        None
                    },
                    meta: object.meta().clone(),
                });
            }
            other => {
                let mut fp = FilePayload::from(other);
                match &mut fp {
                    FilePayload::Image { asset, .. }
                    | FilePayload::AnimatedImage { asset, .. }
                    | FilePayload::Svg { asset, .. } => {
                        if let Ok(aid) = parse_asset_name(asset)
                            && let Some(filename) = asset_filenames.get(&aid)
                        {
                            *asset = filename.clone();
                        }
                    }
                    FilePayload::ComicGrid { root, .. } => {
                        rewrite_comic_node_assets_for_v2(root, &asset_filenames);
                    }
                    FilePayload::Flow { start, end, .. } => {
                        for target in [start.target_mut(), end.target_mut()].into_iter().flatten() {
                            if let Some(key) = crate::io_flow::parse_flow_target_token(target)
                                .and_then(|id| document.object(id))
                                .map(|o| o.key().to_string())
                            {
                                *target = key;
                            }
                        }
                    }
                    _ => {}
                }
                let mut val = serde_json::to_value(&fp).expect("serialize file payload");
                let obj_map = val.as_object_mut().expect("tagged enum is object");
                let kind = obj_map
                    .remove("type")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .expect("tagged enum has type");
                objects.push(V2Object {
                    id: readable_id,
                    kind,
                    name: object.name().to_string(),
                    key: object.key().to_string(),
                    parent,
                    transform: V2Transform::from(object.transform()),
                    data: serde_json::Value::Object(obj_map.clone()),
                    meta: object.meta().clone(),
                });
            }
        }
    }

    let mut raw_conns: Vec<_> = document.iter_connections().collect();
    raw_conns.sort_by_key(|(cid, _)| (cid.index(), cid.generation()));
    let mut wires = Vec::new();
    let mut next_wire = 1usize;
    for (_, conn) in raw_conns {
        let Some(from_id) = id_map.get(&conn.from_object) else {
            continue;
        };
        let Some(to_id) = id_map.get(&conn.to_object) else {
            continue;
        };
        wires.push(V2Wire {
            id: format!("w{next_wire}"),
            from: format!("{from_id}.{}", conn.from_socket.as_str()),
            to: format!("{to_id}.{}", conn.to_socket.as_str()),
        });
        next_wire += 1;
    }

    let view = options.view.filter(|v| {
        v.pan[0].is_finite() && v.pan[1].is_finite() && v.zoom.is_finite() && v.zoom > 0.0
    });
    let mut seen_sel = HashSet::new();
    let selection: Vec<String> = options
        .selection
        .into_iter()
        .filter(|id| seen_sel.insert(*id))
        .filter_map(|id| id_map.get(&id).cloned())
        .collect();

    let saved_at = Local::now().to_rfc3339();
    let manifest = V2Manifest {
        format: FORMAT.to_string(),
        version: VERSION,
        app_name: options.app_name.unwrap_or_default(),
        app_version: options.app_version.unwrap_or_default(),
        saved_at,
        counts: V2Counts {
            objects: objects.len(),
            nodes: nodes.len(),
            wires: wires.len(),
            assets: assets.len(),
        },
        meta: document.meta().clone(),
    };
    let canvas = V2Canvas {
        view,
        selection,
        order,
    };
    let extra_entries = document
        .extra_archive_entries()
        .iter()
        .map(|(k, v)| (k.clone(), Arc::clone(v)))
        .collect();

    V2SnapshotData {
        manifest,
        canvas,
        objects,
        nodes,
        wires,
        assets,
        extra_entries,
    }
}

#[cfg(test)]
pub(crate) fn write_v2_to<W: Write + std::io::Seek>(
    snapshot: &V2SnapshotData,
    writer: W,
) -> Result<(), IoError> {
    let mut zip = ZipWriter::new(writer);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let json_entries: [(&str, Vec<u8>); 5] = [
        (
            MANIFEST_PATH,
            serde_json::to_vec_pretty(&snapshot.manifest)?,
        ),
        (CANVAS_PATH, serde_json::to_vec_pretty(&snapshot.canvas)?),
        (OBJECTS_PATH, serde_json::to_vec_pretty(&snapshot.objects)?),
        (NODES_PATH, serde_json::to_vec_pretty(&snapshot.nodes)?),
        (WIRES_PATH, serde_json::to_vec_pretty(&snapshot.wires)?),
    ];
    for (path, bytes) in json_entries {
        zip.start_file(path, deflated)?;
        zip.write_all(&bytes)?;
    }

    for (filename, bytes) in &snapshot.assets {
        let options = if is_already_compressed_asset(bytes) {
            stored
        } else {
            deflated
        };
        zip.start_file(format!("assets/{filename}"), options)?;
        zip.write_all(bytes)?;
    }
    for (path, bytes) in &snapshot.extra_entries {
        zip.start_file(path, deflated)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

pub(crate) fn is_safe_extension_entry(name: &str) -> bool {
    (name.starts_with("extensions/") || name.starts_with("plugins/"))
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

pub(crate) type V2ArchiveData = (
    Document,
    Option<SavedView>,
    Vec<ObjectId>,
    Option<DocumentMeta>,
);

pub(crate) fn read_v2_archive(
    scanned: &crate::recovery::ScannedPackage,
    report: &mut crate::recovery::RecoveryReport,
) -> Result<V2ArchiveData, IoError> {
    crate::io_recover::load_v2_recovered(scanned, report)
}

#[allow(dead_code)]
fn read_v2_archive_strict(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<V2ArchiveData, IoError> {
    let mut manifest_bytes = None;
    let mut canvas_bytes = None;
    let mut objects_bytes = None;
    let mut nodes_bytes = None;
    let mut wires_bytes = None;
    let mut asset_blobs: HashMap<String, (AssetId, Vec<u8>)> = HashMap::new();
    let mut extra_entries: Vec<(String, Vec<u8>)> = Vec::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.to_string();
        if name.ends_with('/') {
            continue;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        match name.as_str() {
            MANIFEST_PATH => manifest_bytes = Some(buf),
            CANVAS_PATH => canvas_bytes = Some(buf),
            OBJECTS_PATH => objects_bytes = Some(buf),
            NODES_PATH => nodes_bytes = Some(buf),
            WIRES_PATH => wires_bytes = Some(buf),
            _ if name.starts_with("assets/") => {
                let filename = name.strip_prefix("assets/").unwrap();
                let expected_id = parse_v2_asset_filename(filename)?;
                let actual_id = content_digest(&buf);
                if actual_id != expected_id {
                    return Err(IoError::Invalid("asset hash does not match its path"));
                }
                if asset_blobs
                    .insert(filename.to_string(), (expected_id, buf))
                    .is_some()
                {
                    return Err(IoError::Invalid("duplicate asset entry"));
                }
            }
            _ if is_safe_extension_entry(&name) => {
                extra_entries.push((name, buf));
            }
            _ => return Err(IoError::Invalid("unknown zip entry")),
        }
    }

    let manifest: V2Manifest = serde_json::from_slice(
        manifest_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing manifest.json"))?,
    )?;
    if manifest.format != FORMAT {
        return Err(IoError::Invalid("unsupported format"));
    }
    if manifest.version != VERSION {
        return Err(IoError::Invalid("unsupported version"));
    }

    let canvas: V2Canvas = serde_json::from_slice(
        canvas_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing canvas.json"))?,
    )?;
    let objects: Vec<V2Object> = serde_json::from_slice(
        objects_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing objects.json"))?,
    )?;
    let nodes: Vec<V2Node> = serde_json::from_slice(
        nodes_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing graph/nodes.json"))?,
    )?;
    let wires: Vec<V2Wire> = serde_json::from_slice(
        wires_bytes
            .as_deref()
            .ok_or(IoError::Invalid("missing graph/wires.json"))?,
    )?;

    if manifest.counts.objects != objects.len()
        || manifest.counts.nodes != nodes.len()
        || manifest.counts.wires != wires.len()
        || manifest.counts.assets != asset_blobs.len()
    {
        return Err(IoError::Invalid("manifest counts mismatch"));
    }

    let blobs_by_filename: HashMap<String, AssetId> = asset_blobs
        .iter()
        .map(|(name, (id, _))| (name.clone(), *id))
        .collect();
    let blobs_by_id: HashMap<AssetId, Vec<u8>> = asset_blobs
        .into_iter()
        .map(|(_, (id, bytes))| (id, bytes))
        .collect();

    struct PendingRecord {
        str_id: String,
        name: String,
        key: String,
        parent: Option<String>,
        transform: Transform2D,
        payload: Payload,
        preview_cache: Option<AssetId>,
        meta: BTreeMap<String, serde_json::Value>,
    }

    let mut records: HashMap<String, PendingRecord> =
        HashMap::with_capacity(objects.len() + nodes.len());
    let mut used_assets: HashSet<AssetId> = HashSet::new();
    let mut pending_flows = Vec::new();

    for obj in objects {
        if obj.id.is_empty() || records.contains_key(&obj.id) {
            return Err(IoError::Invalid("duplicate object id"));
        }
        let mut map = match obj.data {
            serde_json::Value::Object(m) => m,
            _ => return Err(IoError::Invalid("object data must be an object")),
        };
        if map.contains_key("type") {
            return Err(IoError::Invalid("unexpected type field in object data"));
        }
        map.insert("type".to_string(), serde_json::Value::String(obj.kind));
        let mut fp: FilePayload = serde_json::from_value(serde_json::Value::Object(map))?;
        match &mut fp {
            FilePayload::Image { asset, .. }
            | FilePayload::AnimatedImage { asset, .. }
            | FilePayload::Svg { asset, .. } => {
                let id = blobs_by_filename
                    .get(asset.as_str())
                    .copied()
                    .ok_or(IoError::Invalid("missing asset"))?;
                *asset = id.to_string();
            }
            FilePayload::ComicGrid { root, .. } => {
                rewrite_comic_node_assets_from_v2(root, &blobs_by_filename)?;
            }
            FilePayload::Flow { start, end, .. } => {
                pending_flows.push((
                    obj.id.clone(),
                    crate::io_flow::take_for_placeholder(start),
                    crate::io_flow::take_for_placeholder(end),
                ));
            }
            _ => {}
        }
        let payload = file_payload_into_payload(fp, &blobs_by_id, &mut used_assets)?;
        records.insert(
            obj.id.clone(),
            PendingRecord {
                str_id: obj.id,
                name: obj.name,
                key: obj.key,
                parent: obj.parent,
                transform: obj.transform.into(),
                payload,
                preview_cache: None,
                meta: obj.meta,
            },
        );
    }

    for node in nodes {
        if node.id.is_empty() || records.contains_key(&node.id) {
            return Err(IoError::Invalid("duplicate node id"));
        }
        let width_locked = node.width_locked;
        let height_locked = node.height_locked;
        let frame_locked = node.frame_locked;
        let width = node.width;
        let height = node.height;
        let content_scale = node.content_scale;
        let mut node_payload =
            node_from_serde_parts(&node.kind, node.collapsed, node.params, node.output)?;
        let preview_cache = if let Some(asset_name) = node.preview_cache {
            if node_payload.kind() != NodeKind::ImageOutput {
                return Err(IoError::Invalid("preview_cache on non-output node"));
            }
            let aid = blobs_by_filename
                .get(asset_name.as_str())
                .copied()
                .ok_or(IoError::Invalid("missing preview_cache asset"))?;
            used_assets.insert(aid);
            Some(aid)
        } else {
            None
        };
        apply_saved_node_frame(
            &mut node_payload,
            width_locked,
            height_locked,
            frame_locked,
            width,
            height,
            content_scale,
        );
        let name = if node.name.trim().is_empty() {
            match &node_payload.params {
                NodeParams::Custom(c) if !c.title.trim().is_empty() => c.title.clone(),
                NodeParams::Custom(c) => c.type_id.clone(),
                _ => NodeKind::parse(&node.kind)
                    .map(|k| k.default_title().to_string())
                    .unwrap_or_else(|| node.kind.clone()),
            }
        } else {
            node.name
        };
        let payload = Payload::Node(node_payload);
        records.insert(
            node.id.clone(),
            PendingRecord {
                str_id: node.id,
                name,
                key: node.key,
                parent: node.parent,
                transform: Transform2D {
                    translation: Vec2::new(node.position[0], node.position[1]),
                    rotation: 0.0,
                    scale: Vec2::new(1.0, 1.0),
                },
                payload,
                preview_cache,
                meta: node.meta,
            },
        );
    }

    if blobs_by_id.len() != used_assets.len() {
        return Err(IoError::Invalid("unreferenced asset"));
    }

    // Validate `canvas.order` covers every object/node without duplicates.
    if canvas.order.len() != records.len() {
        return Err(IoError::Invalid("canvas order length mismatch"));
    }
    let mut order_seen = HashSet::with_capacity(canvas.order.len());
    for id in &canvas.order {
        if !records.contains_key(id) || !order_seen.insert(id.as_str()) {
            return Err(IoError::Invalid("invalid canvas order entry"));
        }
    }

    // Validate parent DAG using string IDs before allocating arena IDs.
    for rec in records.values() {
        let Some(mut p) = rec.parent.clone() else {
            continue;
        };
        let mut guard = 0usize;
        loop {
            if p == rec.str_id || guard > records.len() {
                return Err(IoError::Invalid("parent cycle"));
            }
            let Some(parent_rec) = records.get(&p) else {
                return Err(IoError::Invalid("missing parent"));
            };
            guard += 1;
            match &parent_rec.parent {
                Some(next) => p = next.clone(),
                None => break,
            }
        }
    }

    let mut document = Document::new();
    for (k, v) in manifest.meta {
        document.set_meta(k, Some(v));
    }
    for (path, bytes) in extra_entries {
        document.set_extra_archive_entry(path, Some(Arc::from(bytes)));
    }
    for asset in &used_assets {
        if let Some(bytes) = blobs_by_id.get(asset) {
            let staged = document.stage_asset(bytes);
            if staged != *asset {
                return Err(IoError::Invalid("asset hash does not match its path"));
            }
        }
    }

    // Pre-allocate ObjectIds in `canvas.order` (z-index 0, 1, 2...).
    // Insert with parent = None first, then assign parent ObjectIds.
    let mut str_to_obj: HashMap<String, ObjectId> = HashMap::with_capacity(records.len());
    let mut pending_parents: Vec<(ObjectId, String)> = Vec::new();
    for (z, str_id) in canvas.order.iter().enumerate() {
        let rec = records.remove(str_id).expect("validated in order");
        let obj_id = document
            .objects_insert_loaded_v2(rec.name, rec.key, rec.transform, z as i32, rec.payload)
            .ok_or(IoError::Invalid("could not insert v2 object"))?;
        if let Some(preview_asset) = rec.preview_cache
            && !document.set_output_preview_staged(obj_id, preview_asset)
        {
            return Err(IoError::Invalid("missing preview_cache asset"));
        }
        for (mk, mv) in rec.meta {
            document.set_object_meta(obj_id, mk, Some(mv));
        }
        str_to_obj.insert(rec.str_id, obj_id);
        if let Some(parent_str) = rec.parent {
            pending_parents.push((obj_id, parent_str));
        }
    }
    for (child, parent_str) in pending_parents {
        let parent_id = str_to_obj
            .get(&parent_str)
            .copied()
            .ok_or(IoError::Invalid("missing parent"))?;
        document
            .set_parent(child, Some(parent_id))
            .map_err(|_| IoError::Invalid("bad parent"))?;
    }

    // Flow targets name objects by key (or by file id), so they resolve once every object exists.
    for (str_id, start, end) in pending_flows {
        let id = str_to_obj[&str_id];
        let Some(Payload::Flow(mut flow)) = document.object_payload(id) else {
            continue;
        };
        let mut resolve = |name: &str| {
            document
                .object_by_key(name)
                .or_else(|| str_to_obj.get(name).copied())
                .filter(|&target| document.is_flow_target(target))
        };
        flow.start = crate::io_flow::end_from_file(start, &mut resolve)
            .map_err(|_| IoError::Invalid("missing flow target"))?;
        flow.end = crate::io_flow::end_from_file(end, &mut resolve)
            .map_err(|_| IoError::Invalid("missing flow target"))?;
        document.replace_payload(id, Payload::Flow(flow));
    }

    let mut wire_ids = HashSet::with_capacity(wires.len());
    for wire in wires {
        if wire.id.is_empty() || !wire_ids.insert(wire.id) {
            return Err(IoError::Invalid("duplicate wire id"));
        }
        let (from_str, from_sock_str) = wire
            .from
            .split_once('.')
            .ok_or(IoError::Invalid("bad wire source endpoint"))?;
        let (to_str, to_sock_str) = wire
            .to
            .split_once('.')
            .ok_or(IoError::Invalid("bad wire target endpoint"))?;
        let from_object = str_to_obj
            .get(from_str)
            .copied()
            .ok_or(IoError::Invalid("missing wire source object"))?;
        let to_object = str_to_obj
            .get(to_str)
            .copied()
            .ok_or(IoError::Invalid("missing wire target object"))?;
        let from_socket =
            SocketKey::intern(from_sock_str).ok_or(IoError::Invalid("unknown socket"))?;
        let to_socket = SocketKey::intern(to_sock_str).ok_or(IoError::Invalid("unknown socket"))?;
        // Resize used to take a Vec2, then separate Width and Height inputs.
        // The connected image now supplies that size, so those wires are dropped.
        if matches!(
            document.object_payload(to_object),
            Some(Payload::Node(node)) if matches!(node.params, NodeParams::ResizeImage { .. })
        ) && matches!(
            to_socket,
            SocketKey::VECTOR | SocketKey::WIDTH | SocketKey::HEIGHT
        ) {
            continue;
        }
        // Image Input used to expose a Vec2 named `vector`; it now exposes separate
        // `width`, `height`, and `name` outputs matching canvas Image objects.
        if from_socket == SocketKey::VECTOR
            && matches!(
                document.object_payload(from_object),
                Some(Payload::Node(node)) if matches!(node.params, NodeParams::ImageInput { .. })
            )
        {
            continue;
        }
        document
            .connect(from_object, from_socket, to_object, to_socket)
            .map_err(crate::io::connection_error)?;
    }

    let saved_view = canvas.view.filter(|v| {
        v.pan[0].is_finite() && v.pan[1].is_finite() && v.zoom.is_finite() && v.zoom > 0.0
    });
    let mut seen_sel = HashSet::new();
    let selection: Vec<ObjectId> = canvas
        .selection
        .into_iter()
        .filter_map(|s| str_to_obj.get(&s).copied())
        .filter(|id| seen_sel.insert(*id))
        .collect();

    let saved_at_unix = DateTime::parse_from_rfc3339(&manifest.saved_at)
        .map(|dt| dt.timestamp().max(0) as u64)
        .unwrap_or(0);
    let meta =
        if !manifest.app_name.is_empty() || !manifest.app_version.is_empty() || saved_at_unix > 0 {
            Some(DocumentMeta {
                saved_at_unix,
                app_name: manifest.app_name,
                app_version: manifest.app_version,
            })
        } else {
            None
        };

    Ok((document, saved_view, selection, meta))
}

impl Document {
    fn objects_insert_loaded_v2(
        &mut self,
        name: String,
        key: String,
        transform: Transform2D,
        z_index: i32,
        payload: Payload,
    ) -> Option<ObjectId> {
        let payload_id = self.payloads_insert_loaded_v2(payload)?;
        let id = self.insert_loaded_object_record(name, None, transform, z_index, payload_id, key);
        Some(id)
    }

    fn payloads_insert_loaded_v2(&mut self, payload: Payload) -> Option<PayloadId> {
        if !self.retain_payload_checked(&payload) {
            return None;
        }
        Some(self.insert_loaded_payload_record(payload))
    }
}
