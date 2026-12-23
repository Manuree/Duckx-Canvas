//! Deterministic 2D canvas, layout, and node-graph linter for headless AI workflows.

use serde::Serialize;

use crate::ObjectId;
use crate::data::{Document, NodeKind, NodeParams, Payload, SocketKey, is_clip_group, is_frame};
use crate::math::Aabb;

/// Severity level for a [`LintFinding`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LintSeverity {
    Error,
    Warning,
    Info,
}

impl LintSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// Machine-readable diagnostic identifier for [`LintFinding`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LintCode {
    DegenerateBounds,
    ZeroSize,
    MissingAsset,
    OverflowFrame,
    SiblingOverlap,
    UnconnectedSink,
    /// Unwired Noise whose width times height is above 2048×2048.
    NoisePixelBudget,
    FlowDetached,
    FlowPointerUnlabeled,
}

impl LintCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DegenerateBounds => "DEGENERATE_BOUNDS",
            Self::ZeroSize => "ZERO_SIZE",
            Self::MissingAsset => "MISSING_ASSET",
            Self::OverflowFrame => "OVERFLOW_FRAME",
            Self::SiblingOverlap => "SIBLING_OVERLAP",
            Self::UnconnectedSink => "UNCONNECTED_SINK",
            Self::NoisePixelBudget => "NOISE_PIXEL_BUDGET",
            Self::FlowDetached => "FLOW_DETACHED",
            Self::FlowPointerUnlabeled => "FLOW_POINTER_UNLABELED",
        }
    }
}

/// Unwired Noise above 2048×2048 pixels is expensive to generate headlessly.
const NOISE_UNWIRED_PIXEL_BUDGET: u64 = 2048 * 2048;

/// Single diagnostic emitted by [`lint_document`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintFinding {
    pub code: LintCode,
    pub severity: LintSeverity,
    pub keys: Vec<String>,
    pub message: String,
}

/// Configuration options controlling [`lint_document`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LintOptions {
    pub overlap_tolerance: f32,
    pub check_sibling_overlap: bool,
    pub check_frame_overflow: bool,
}

impl Default for LintOptions {
    fn default() -> Self {
        Self {
            overlap_tolerance: 1.0,
            check_sibling_overlap: true,
            check_frame_overflow: true,
        }
    }
}

/// Complete deterministic lint output for a [`Document`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintReport {
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub findings: Vec<LintFinding>,
}

impl LintReport {
    /// Returns `"OK lint: 0 findings"` when clean, or a compact human/LLM-readable summary.
    pub fn summary_text(&self) -> String {
        if self.findings.is_empty() {
            return "OK lint: 0 findings".to_string();
        }
        let mut lines = Vec::with_capacity(self.findings.len() + 1);
        lines.push(format!(
            "lint: {} finding(s) ({} error(s), {} warning(s))",
            self.findings.len(),
            self.error_count,
            self.warning_count
        ));
        for finding in &self.findings {
            let keys = if finding.keys.is_empty() {
                String::new()
            } else {
                format!(" [{}]", finding.keys.join(", "))
            };
            lines.push(format!(
                "[{}] {}{}: {}",
                finding.severity.as_str(),
                finding.code.as_str(),
                keys,
                finding.message
            ));
        }
        lines.join("\n")
    }
}

struct LeafItem {
    parent: Option<ObjectId>,
    key: String,
    payload: Payload,
    aabb: Aabb,
}

fn is_aabb_finite(aabb: Aabb) -> bool {
    aabb.min.x.is_finite()
        && aabb.min.y.is_finite()
        && aabb.max.x.is_finite()
        && aabb.max.y.is_finite()
}

fn encloses(outer: Aabb, inner: Aabb, tol: f32) -> bool {
    outer.min.x <= inner.min.x + tol
        && outer.min.y <= inner.min.y + tol
        && outer.max.x >= inner.max.x - tol
        && outer.max.y >= inner.max.y - tol
}

fn is_intentional_label_overlay(a: &LeafItem, b: &LeafItem, tol: f32) -> bool {
    let check = |outer: &LeafItem, inner: &LeafItem| {
        matches!(outer.payload, Payload::Path(_) | Payload::Image(_))
            && matches!(inner.payload, Payload::Text(_) | Payload::Svg(_))
            && encloses(outer.aabb, inner.aabb, tol)
    };
    check(a, b) || check(b, a)
}

fn lint_flow(name: &str, key: &str, flow: &crate::data::Flow, findings: &mut Vec<LintFinding>) {
    let loose = [flow.start.target(), flow.end.target()]
        .into_iter()
        .filter(Option::is_none)
        .count();
    if loose > 0 {
        findings.push(LintFinding {
            code: LintCode::FlowDetached,
            severity: LintSeverity::Warning,
            keys: vec![key.to_string()],
            message: format!("Flow `{name}` has {loose} end(s) not attached to an object"),
        });
    }
    let unlabeled = [flow.start.pointer(), flow.end.pointer()]
        .into_iter()
        .flatten()
        .filter(|p| p.note.is_none())
        .count();
    if unlabeled > 0 {
        findings.push(LintFinding {
            code: LintCode::FlowPointerUnlabeled,
            severity: LintSeverity::Info,
            keys: vec![key.to_string()],
            message: format!(
                "Flow `{name}` has {unlabeled} pointer(s) without a note describing the spot"
            ),
        });
    }
}

/// Runs deterministic geometry, asset, layout, and graph checks on `doc`.
pub fn lint_document(doc: &Document, opts: &LintOptions) -> LintReport {
    let tol = if opts.overlap_tolerance.is_finite() {
        opts.overlap_tolerance.max(0.0)
    } else {
        1.0
    };
    let mut findings = Vec::new();
    let mut leaves: Vec<LeafItem> = Vec::new();

    for id in doc.stack_order() {
        let Some(obj) = doc.object(id) else {
            continue;
        };
        let Some(payload) = doc.object_payload(id) else {
            continue;
        };
        let key = obj.key().to_string();
        let tf = obj.transform();
        let aabb_opt = doc.world_aabb(id);

        let transform_finite = tf.translation.x.is_finite()
            && tf.translation.y.is_finite()
            && tf.scale.x.is_finite()
            && tf.scale.y.is_finite()
            && tf.rotation.is_finite();
        let bounds_finite = aabb_opt.is_none_or(is_aabb_finite);

        if !transform_finite || !bounds_finite {
            findings.push(LintFinding {
                code: LintCode::DegenerateBounds,
                severity: LintSeverity::Error,
                keys: vec![key.clone()],
                message: format!("Object `{}` has non-finite transform or bounds", obj.name()),
            });
            continue;
        }

        if let Some(aabb) = aabb_opt
            && !matches!(
                payload,
                Payload::Group(_) | Payload::Line(_) | Payload::Flow(_)
            )
            && (aabb.width() <= 1e-3 || aabb.height() <= 1e-3)
        {
            findings.push(LintFinding {
                code: LintCode::ZeroSize,
                severity: LintSeverity::Warning,
                keys: vec![key.clone()],
                message: format!(
                    "Object `{}` has near-zero extent ({:.3}x{:.3})",
                    obj.name(),
                    aabb.width(),
                    aabb.height()
                ),
            });
        }

        match &payload {
            Payload::Image(img) if doc.asset_bytes(img.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "Image `{}` references missing asset `{}`",
                        obj.name(),
                        img.asset
                    ),
                });
            }
            Payload::AnimatedImage(anim) if doc.asset_bytes(anim.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "Animated image `{}` references missing asset `{}`",
                        obj.name(),
                        anim.asset
                    ),
                });
            }
            Payload::Svg(svg) if doc.asset_bytes(svg.asset).is_none() => {
                findings.push(LintFinding {
                    code: LintCode::MissingAsset,
                    severity: LintSeverity::Error,
                    keys: vec![key.clone()],
                    message: format!(
                        "SVG `{}` references missing asset `{}`",
                        obj.name(),
                        svg.asset
                    ),
                });
            }
            _ => {}
        }

        if let Payload::Flow(flow) = &payload {
            lint_flow(obj.name(), &key, flow, &mut findings);
        }

        if let Payload::Node(node) = &payload
            && let NodeParams::Noise(noise) = &node.params
            && doc.effective_input(id, SocketKey::IMAGE).is_none()
        {
            let pixels = u64::from(noise.width) * u64::from(noise.height);
            if pixels > NOISE_UNWIRED_PIXEL_BUDGET {
                findings.push(LintFinding {
                    code: LintCode::NoisePixelBudget,
                    severity: LintSeverity::Warning,
                    keys: vec![key.clone()],
                    message: format!(
                        "Noise `{}` asks for {}×{} pixels ({pixels}) with no image wired, above the {NOISE_UNWIRED_PIXEL_BUDGET} pixel budget",
                        obj.name(),
                        noise.width,
                        noise.height
                    ),
                });
            }
        }

        if let Payload::Node(node) = &payload
            && node.kind() == NodeKind::ImageOutput
            && doc.connections_to(id).is_empty()
        {
            findings.push(LintFinding {
                code: LintCode::UnconnectedSink,
                severity: LintSeverity::Warning,
                keys: vec![key.clone()],
                message: format!("ImageOutput sink `{}` has no connected input", obj.name()),
            });
        }

        if opts.check_frame_overflow
            && let Some(parent_id) = obj.parent()
            && is_frame(doc, parent_id)
            && let Some(child_aabb) = aabb_opt
            && let Some(frame_aabb) = doc.world_aabb(parent_id)
            && is_aabb_finite(frame_aabb)
        {
            let overflows = child_aabb.min.x < frame_aabb.min.x - tol
                || child_aabb.min.y < frame_aabb.min.y - tol
                || child_aabb.max.x > frame_aabb.max.x + tol
                || child_aabb.max.y > frame_aabb.max.y + tol;
            if overflows {
                let frame_obj = doc.object(parent_id);
                let frame_key = frame_obj.map(|o| o.key().to_string()).unwrap_or_default();
                let frame_name = frame_obj.map(|o| o.name()).unwrap_or("Frame");
                findings.push(LintFinding {
                    code: LintCode::OverflowFrame,
                    severity: LintSeverity::Warning,
                    keys: vec![key.clone(), frame_key],
                    message: format!(
                        "Object `{}` extends outside parent Frame `{}`",
                        obj.name(),
                        frame_name
                    ),
                });
            }
        }

        if opts.check_sibling_overlap
            && let Some(aabb) = aabb_opt
            && !matches!(
                payload,
                Payload::Frame(_)
                    | Payload::Group(_)
                    | Payload::Line(_)
                    | Payload::Draw(_)
                    | Payload::Flow(_)
            )
            && !obj.parent().is_some_and(|p| is_clip_group(doc, p))
        {
            leaves.push(LeafItem {
                parent: obj.parent(),
                key,
                payload,
                aabb,
            });
        }
    }

    if opts.check_sibling_overlap {
        for i in 0..leaves.len() {
            for j in (i + 1)..leaves.len() {
                let a = &leaves[i];
                let b = &leaves[j];
                if a.parent != b.parent {
                    continue;
                }
                let ox = a.aabb.max.x.min(b.aabb.max.x) - a.aabb.min.x.max(b.aabb.min.x);
                let oy = a.aabb.max.y.min(b.aabb.max.y) - a.aabb.min.y.max(b.aabb.min.y);
                if ox > tol && oy > tol && !is_intentional_label_overlay(a, b, tol) {
                    findings.push(LintFinding {
                        code: LintCode::SiblingOverlap,
                        severity: LintSeverity::Warning,
                        keys: vec![a.key.clone(), b.key.clone()],
                        message: format!(
                            "Sibling objects `{}` and `{}` overlap by {:.1}x{:.1}",
                            a.key, b.key, ox, oy
                        ),
                    });
                }
            }
        }
    }

    let error_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Error)
        .count();
    let warning_count = findings
        .iter()
        .filter(|f| f.severity == LintSeverity::Warning)
        .count();
    LintReport {
        ok: error_count == 0,
        error_count,
        warning_count,
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Frame, NodePayload, NoiseParams, Text, VectorPath};
    use crate::math::{Transform2D, Vec2};

    fn at(x: f32, y: f32) -> Transform2D {
        Transform2D {
            translation: Vec2::new(x, y),
            ..Transform2D::IDENTITY
        }
    }

    #[test]
    fn clean_document_and_intentional_button_label_report_zero_findings() {
        let mut doc = Document::new();
        let frame_id = doc
            .add_frame("Card", Frame::new(300.0, 200.0), at(0.0, 0.0), None)
            .unwrap();
        doc.add_path(
            "BtnBox",
            VectorPath::rectangle(160.0, 64.0, 8.0),
            at(20.0, 20.0),
            Some(frame_id),
        )
        .unwrap();
        let mut label = Text::new("Submit");
        label.width = 120.0;
        doc.add_text("BtnLabel", label, at(40.0, 27.0), Some(frame_id))
            .unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        assert!(report.ok);
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert_eq!(report.summary_text(), "OK lint: 0 findings");
    }

    #[test]
    fn detects_overflow_frame_sibling_overlap_unconnected_sink_and_zero_size() {
        let mut doc = Document::new();
        let frame_id = doc
            .add_frame("Panel", Frame::new(100.0, 100.0), at(0.0, 0.0), None)
            .unwrap();
        doc.add_path(
            "Outside",
            VectorPath::rectangle(60.0, 40.0, 0.0),
            at(70.0, 20.0),
            Some(frame_id),
        )
        .unwrap();

        doc.add_path(
            "BoxA",
            VectorPath::rectangle(80.0, 80.0, 0.0),
            at(300.0, 0.0),
            None,
        )
        .unwrap();
        doc.add_path(
            "BoxB",
            VectorPath::rectangle(80.0, 80.0, 0.0),
            at(330.0, 20.0),
            None,
        )
        .unwrap();

        let mut t1 = Text::new("Title");
        t1.width = 100.0;
        doc.add_text("T1", t1, at(0.0, 300.0), None).unwrap();
        let mut t2 = Text::new("Subtitle");
        t2.width = 100.0;
        doc.add_text("T2", t2, at(10.0, 305.0), None).unwrap();

        doc.add_node(
            "Sink",
            NodePayload::new(NodeKind::ImageOutput),
            at(500.0, 0.0),
            None,
        )
        .unwrap();

        let zero = VectorPath::try_new(
            vec![
                crate::data::PathPoint::corner(Vec2::ZERO),
                crate::data::PathPoint::corner(Vec2::ZERO),
            ],
            true,
        )
        .unwrap();
        doc.add_path("Zero", zero, at(700.0, 0.0), None).unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        let codes: Vec<LintCode> = report.findings.iter().map(|f| f.code).collect();
        assert!(codes.contains(&LintCode::OverflowFrame), "{codes:?}");
        assert!(codes.contains(&LintCode::SiblingOverlap), "{codes:?}");
        assert!(codes.contains(&LintCode::UnconnectedSink), "{codes:?}");
        assert!(codes.contains(&LintCode::ZeroSize), "{codes:?}");
        assert_eq!(
            codes
                .iter()
                .filter(|&&c| c == LintCode::SiblingOverlap)
                .count(),
            2
        );
    }

    #[test]
    fn noise_pixel_budget_warns_only_for_a_large_unwired_node() {
        let mut doc = Document::new();
        doc.add_node(
            "Quiet",
            NodePayload::new(NodeKind::Noise),
            at(0.0, 0.0),
            None,
        )
        .unwrap();
        doc.add_node(
            "Huge",
            NodePayload::from_params(
                NodeParams::Noise(NoiseParams {
                    width: 4096,
                    height: 4096,
                    ..NoiseParams::default()
                }),
                false,
            ),
            at(800.0, 0.0),
            None,
        )
        .unwrap();
        let driven = doc
            .add_node(
                "Driven",
                NodePayload::from_params(
                    NodeParams::Noise(NoiseParams {
                        width: 4096,
                        height: 4096,
                        ..NoiseParams::default()
                    }),
                    false,
                ),
                at(1600.0, 0.0),
                None,
            )
            .unwrap();
        let page = doc
            .add_node(
                "Page",
                NodePayload::new(NodeKind::Blank),
                at(0.0, 800.0),
                None,
            )
            .unwrap();
        doc.connect(page, SocketKey::IMAGE, driven, SocketKey::IMAGE)
            .unwrap();
        doc.add_node(
            "Exact",
            NodePayload::from_params(
                NodeParams::Noise(NoiseParams {
                    width: 2048,
                    height: 2048,
                    ..NoiseParams::default()
                }),
                false,
            ),
            at(2400.0, 0.0),
            None,
        )
        .unwrap();

        let report = lint_document(&doc, &LintOptions::default());
        let hits: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.code == LintCode::NoisePixelBudget)
            .collect();
        assert_eq!(hits.len(), 1, "{:?}", report.findings);
        assert!(hits[0].message.contains("Huge"));
        assert!(hits[0].message.contains("4096"));
    }
}
