//! Blender-inspired scalar and vector math node operations.
//!
//! Used by [`super::node_payload::NodeKind::Math`], [`super::node_payload::NodeKind::VectorMath`],
//! [`super::node_payload::NodeKind::MapRange`], and [`super::node_payload::NodeKind::Clamp`].

const EPS: f32 = 1e-6;

#[inline]
fn sanitize_finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn safe_div(a: f32, b: f32) -> f32 {
    if b.abs() <= EPS { 0.0 } else { a / b }
}

#[inline]
fn safe_floored_mod(a: f32, b: f32) -> f32 {
    if b.abs() <= EPS {
        0.0
    } else {
        a - (a / b).floor() * b
    }
}

#[inline]
fn safe_wrap(value: f32, max: f32, min: f32) -> f32 {
    let range = max - min;
    if range.abs() > EPS {
        value - range * ((value - min) / range).floor()
    } else {
        min
    }
}

#[inline]
fn safe_snap(value: f32, inc: f32) -> f32 {
    if inc.abs() > EPS {
        (value / inc).floor() * inc
    } else {
        0.0
    }
}

#[inline]
fn smooth_min(a: f32, b: f32, c: f32) -> f32 {
    if c.abs() <= EPS {
        return a.min(b);
    }
    let h = ((c - (a - b).abs()).max(0.0)) / c;
    a.min(b) - h * h * h * c * (1.0 / 6.0)
}

#[inline]
fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// Scalar math operation for [`super::node_payload::NodeKind::Math`] (Blender `NODE_MATH_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathOp {
    // Functions (11)
    #[default]
    Add,
    Sub,
    Mul,
    Div,
    MultiplyAdd,
    Power,
    Logarithm,
    Sqrt,
    InverseSqrt,
    Absolute,
    Exponent,
    // Comparison (8)
    Minimum,
    Maximum,
    LessThan,
    GreaterThan,
    Sign,
    Compare,
    SmoothMin,
    SmoothMax,
    // Rounding (10)
    Round,
    Floor,
    Ceil,
    Trunc,
    Fract,
    Modulo,
    FlooredModulo,
    Wrap,
    Snap,
    PingPong,
    // Trigonometric (10)
    Sine,
    Cosine,
    Tangent,
    Arcsine,
    Arccosine,
    Arctangent,
    Arctan2,
    Sinh,
    Cosh,
    Tanh,
    // Conversion (2)
    ToRadians,
    ToDegrees,
}

impl MathOp {
    pub const ALL: [MathOp; 41] = [
        // Functions
        Self::Add,
        Self::Sub,
        Self::Mul,
        Self::Div,
        Self::MultiplyAdd,
        Self::Power,
        Self::Logarithm,
        Self::Sqrt,
        Self::InverseSqrt,
        Self::Absolute,
        Self::Exponent,
        // Comparison
        Self::Minimum,
        Self::Maximum,
        Self::LessThan,
        Self::GreaterThan,
        Self::Sign,
        Self::Compare,
        Self::SmoothMin,
        Self::SmoothMax,
        // Rounding
        Self::Round,
        Self::Floor,
        Self::Ceil,
        Self::Trunc,
        Self::Fract,
        Self::Modulo,
        Self::FlooredModulo,
        Self::Wrap,
        Self::Snap,
        Self::PingPong,
        // Trigonometric
        Self::Sine,
        Self::Cosine,
        Self::Tangent,
        Self::Arcsine,
        Self::Arccosine,
        Self::Arctangent,
        Self::Arctan2,
        Self::Sinh,
        Self::Cosh,
        Self::Tanh,
        // Conversion
        Self::ToRadians,
        Self::ToDegrees,
    ];

    pub const GROUPS: &'static [(&'static str, &'static [MathOp])] = &[
        (
            "Functions",
            &[
                Self::Add,
                Self::Sub,
                Self::Mul,
                Self::Div,
                Self::MultiplyAdd,
                Self::Power,
                Self::Logarithm,
                Self::Sqrt,
                Self::InverseSqrt,
                Self::Absolute,
                Self::Exponent,
            ],
        ),
        (
            "Comparison",
            &[
                Self::Minimum,
                Self::Maximum,
                Self::LessThan,
                Self::GreaterThan,
                Self::Sign,
                Self::Compare,
                Self::SmoothMin,
                Self::SmoothMax,
            ],
        ),
        (
            "Rounding",
            &[
                Self::Round,
                Self::Floor,
                Self::Ceil,
                Self::Trunc,
                Self::Fract,
                Self::Modulo,
                Self::FlooredModulo,
                Self::Wrap,
                Self::Snap,
                Self::PingPong,
            ],
        ),
        (
            "Trigonometric",
            &[
                Self::Sine,
                Self::Cosine,
                Self::Tangent,
                Self::Arcsine,
                Self::Arccosine,
                Self::Arctangent,
                Self::Arctan2,
                Self::Sinh,
                Self::Cosh,
                Self::Tanh,
            ],
        ),
        ("Conversion", &[Self::ToRadians, Self::ToDegrees]),
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::MultiplyAdd => "multiply_add",
            Self::Power => "power",
            Self::Logarithm => "logarithm",
            Self::Sqrt => "sqrt",
            Self::InverseSqrt => "inverse_sqrt",
            Self::Absolute => "absolute",
            Self::Exponent => "exponent",
            Self::Minimum => "minimum",
            Self::Maximum => "maximum",
            Self::LessThan => "less_than",
            Self::GreaterThan => "greater_than",
            Self::Sign => "sign",
            Self::Compare => "compare",
            Self::SmoothMin => "smooth_min",
            Self::SmoothMax => "smooth_max",
            Self::Round => "round",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
            Self::Trunc => "trunc",
            Self::Fract => "fract",
            Self::Modulo => "modulo",
            Self::FlooredModulo => "floored_modulo",
            Self::Wrap => "wrap",
            Self::Snap => "snap",
            Self::PingPong => "pingpong",
            Self::Sine => "sine",
            Self::Cosine => "cosine",
            Self::Tangent => "tangent",
            Self::Arcsine => "arcsine",
            Self::Arccosine => "arccosine",
            Self::Arctangent => "arctangent",
            Self::Arctan2 => "arctan2",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::ToRadians => "radians",
            Self::ToDegrees => "degrees",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "add" => Some(Self::Add),
            "sub" | "subtract" => Some(Self::Sub),
            "mul" | "multiply" => Some(Self::Mul),
            "div" | "divide" => Some(Self::Div),
            "multiply_add" => Some(Self::MultiplyAdd),
            "power" | "pow" => Some(Self::Power),
            "logarithm" | "log" => Some(Self::Logarithm),
            "sqrt" => Some(Self::Sqrt),
            "inverse_sqrt" | "inv_sqrt" => Some(Self::InverseSqrt),
            "absolute" | "abs" => Some(Self::Absolute),
            "exponent" | "exp" => Some(Self::Exponent),
            "minimum" | "min" => Some(Self::Minimum),
            "maximum" | "max" => Some(Self::Maximum),
            "less_than" => Some(Self::LessThan),
            "greater_than" => Some(Self::GreaterThan),
            "sign" => Some(Self::Sign),
            "compare" => Some(Self::Compare),
            "smooth_min" => Some(Self::SmoothMin),
            "smooth_max" => Some(Self::SmoothMax),
            "round" => Some(Self::Round),
            "floor" => Some(Self::Floor),
            "ceil" => Some(Self::Ceil),
            "trunc" | "truncate" => Some(Self::Trunc),
            "fract" | "fraction" => Some(Self::Fract),
            "modulo" | "mod" => Some(Self::Modulo),
            "floored_modulo" => Some(Self::FlooredModulo),
            "wrap" => Some(Self::Wrap),
            "snap" => Some(Self::Snap),
            "pingpong" | "ping_pong" => Some(Self::PingPong),
            "sine" | "sin" => Some(Self::Sine),
            "cosine" | "cos" => Some(Self::Cosine),
            "tangent" | "tan" => Some(Self::Tangent),
            "arcsine" | "asin" => Some(Self::Arcsine),
            "arccosine" | "acos" => Some(Self::Arccosine),
            "arctangent" | "atan" => Some(Self::Arctangent),
            "arctan2" | "atan2" => Some(Self::Arctan2),
            "sinh" => Some(Self::Sinh),
            "cosh" => Some(Self::Cosh),
            "tanh" => Some(Self::Tanh),
            "radians" | "to_radians" => Some(Self::ToRadians),
            "degrees" | "to_degrees" => Some(Self::ToDegrees),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Sub => "Subtract",
            Self::Mul => "Multiply",
            Self::Div => "Divide",
            Self::MultiplyAdd => "Multiply Add",
            Self::Power => "Power",
            Self::Logarithm => "Logarithm",
            Self::Sqrt => "Square Root",
            Self::InverseSqrt => "Inverse Sqrt",
            Self::Absolute => "Absolute",
            Self::Exponent => "Exponent",
            Self::Minimum => "Minimum",
            Self::Maximum => "Maximum",
            Self::LessThan => "Less Than",
            Self::GreaterThan => "Greater Than",
            Self::Sign => "Sign",
            Self::Compare => "Compare",
            Self::SmoothMin => "Smooth Min",
            Self::SmoothMax => "Smooth Max",
            Self::Round => "Round",
            Self::Floor => "Floor",
            Self::Ceil => "Ceil",
            Self::Trunc => "Truncate",
            Self::Fract => "Fraction",
            Self::Modulo => "Modulo",
            Self::FlooredModulo => "Floored Modulo",
            Self::Wrap => "Wrap",
            Self::Snap => "Snap",
            Self::PingPong => "Ping-Pong",
            Self::Sine => "Sine",
            Self::Cosine => "Cosine",
            Self::Tangent => "Tangent",
            Self::Arcsine => "Arcsine",
            Self::Arccosine => "Arccosine",
            Self::Arctangent => "Arctangent",
            Self::Arctan2 => "Arctan2",
            Self::Sinh => "Hyperbolic Sine",
            Self::Cosh => "Hyperbolic Cosine",
            Self::Tanh => "Hyperbolic Tangent",
            Self::ToRadians => "To Radians",
            Self::ToDegrees => "To Degrees",
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "×",
            Self::Div => "÷",
            _ => self.label(),
        }
    }

    /// Number of inputs used by this operation (`1`, `2`, or `3`).
    pub const fn arity(self) -> u8 {
        match self {
            Self::Sqrt
            | Self::InverseSqrt
            | Self::Absolute
            | Self::Exponent
            | Self::Sign
            | Self::Round
            | Self::Floor
            | Self::Ceil
            | Self::Trunc
            | Self::Fract
            | Self::Sine
            | Self::Cosine
            | Self::Tangent
            | Self::Arcsine
            | Self::Arccosine
            | Self::Arctangent
            | Self::Sinh
            | Self::Cosh
            | Self::Tanh
            | Self::ToRadians
            | Self::ToDegrees => 1,
            Self::MultiplyAdd
            | Self::Compare
            | Self::SmoothMin
            | Self::SmoothMax
            | Self::Wrap => 3,
            _ => 2,
        }
    }

    /// Display labels for inputs `(A, B, C)` matching Blender's Math node.
    pub const fn input_labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::MultiplyAdd => ("Value", "Multiplier", "Addend"),
            Self::Power => ("Base", "Exponent", ""),
            Self::Logarithm => ("Value", "Base", ""),
            Self::Compare => ("Value A", "Value B", "Epsilon"),
            Self::SmoothMin | Self::SmoothMax => ("Value A", "Value B", "Distance"),
            Self::Wrap => ("Value", "Max", "Min"),
            Self::Snap => ("Value", "Increment", ""),
            Self::PingPong => ("Value", "Scale", ""),
            Self::Arctan2 => ("Y", "X", ""),
            _ if self.arity() == 1 => ("Value", "", ""),
            _ => ("A", "B", ""),
        }
    }

    pub const fn is_legacy_share_op(self) -> bool {
        matches!(self, Self::Add | Self::Sub | Self::Mul | Self::Div)
    }

    pub fn eval(self, a: f32, b: f32) -> f32 {
        self.eval3(a, b, 0.0, false)
    }

    pub fn eval3(self, a: f32, b: f32, c: f32, clamp: bool) -> f32 {
        let out = match self {
            Self::Add => a + b,
            Self::Sub => a - b,
            Self::Mul => a * b,
            Self::Div => safe_div(a, b),
            Self::MultiplyAdd => a * b + c,
            Self::Power => {
                if a >= 0.0 || b.fract() == 0.0 {
                    a.powf(b)
                } else {
                    0.0
                }
            }
            Self::Logarithm => {
                if a > 0.0 && b > 0.0 && (b - 1.0).abs() > EPS {
                    a.ln() / b.ln()
                } else {
                    0.0
                }
            }
            Self::Sqrt => {
                if a >= 0.0 {
                    a.sqrt()
                } else {
                    0.0
                }
            }
            Self::InverseSqrt => {
                if a > EPS {
                    1.0 / a.sqrt()
                } else {
                    0.0
                }
            }
            Self::Absolute => a.abs(),
            Self::Exponent => a.exp(),
            Self::Minimum => a.min(b),
            Self::Maximum => a.max(b),
            Self::LessThan => {
                if a < b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::GreaterThan => {
                if a > b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Sign => {
                if a > 0.0 {
                    1.0
                } else if a < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            Self::Compare => {
                if (a - b).abs() <= c.max(0.0) {
                    1.0
                } else {
                    0.0
                }
            }
            Self::SmoothMin => smooth_min(a, b, c),
            Self::SmoothMax => -smooth_min(-a, -b, c),
            Self::Round => a.round(),
            Self::Floor => a.floor(),
            Self::Ceil => a.ceil(),
            Self::Trunc => a.trunc(),
            Self::Fract => fract(a),
            Self::Modulo => {
                if b.abs() <= EPS {
                    0.0
                } else {
                    a % b
                }
            }
            Self::FlooredModulo => safe_floored_mod(a, b),
            Self::Wrap => safe_wrap(a, b, c),
            Self::Snap => safe_snap(a, b),
            Self::PingPong => {
                if b.abs() <= EPS {
                    0.0
                } else {
                    let two_s = b * 2.0;
                    (fract((a - b) / two_s) * two_s - b).abs()
                }
            }
            Self::Sine => a.sin(),
            Self::Cosine => a.cos(),
            Self::Tangent => a.tan(),
            Self::Arcsine => {
                if (-1.0..=1.0).contains(&a) {
                    a.asin()
                } else {
                    0.0
                }
            }
            Self::Arccosine => {
                if (-1.0..=1.0).contains(&a) {
                    a.acos()
                } else {
                    0.0
                }
            }
            Self::Arctangent => a.atan(),
            Self::Arctan2 => a.atan2(b),
            Self::Sinh => a.sinh(),
            Self::Cosh => a.cosh(),
            Self::Tanh => a.tanh(),
            Self::ToRadians => a.to_radians(),
            Self::ToDegrees => a.to_degrees(),
        };
        let sanitized = sanitize_finite(out);
        if clamp {
            sanitized.clamp(0.0, 1.0)
        } else {
            sanitized
        }
    }
}

/// Interpretation of RGB channels when decoding/encoding images on [`super::node_payload::NodeKind::VectorMath`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VectorSpace {
    /// Channels map linearly between `0..=255` and `0.0..=1.0` (standard color / data).
    #[default]
    Unit,
    /// Channels map between `0..=255` and `-1.0..=1.0` (tangent-space normal maps).
    Signed,
}

impl VectorSpace {
    pub const ALL: [VectorSpace; 2] = [Self::Unit, Self::Signed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unit => "unit",
            Self::Signed => "signed",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "unit" | "color" | "0_1" => Some(Self::Unit),
            "signed" | "normal" | "-1_1" => Some(Self::Signed),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Unit => "0..1",
            Self::Signed => "-1..1",
        }
    }
}

/// Vector math operation for [`super::node_payload::NodeKind::VectorMath`] (Blender `NODE_VECTOR_MATH_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VectorMathOp {
    // Arithmetic (6)
    #[default]
    Add,
    Sub,
    Mul,
    Div,
    MultiplyAdd,
    Scale,
    // Vector (9)
    CrossProduct,
    DotProduct,
    Project,
    Reflect,
    Refract,
    Faceforward,
    Distance,
    Length,
    Normalize,
    // Rounding (9)
    Absolute,
    Minimum,
    Maximum,
    Floor,
    Ceil,
    Fract,
    Modulo,
    Wrap,
    Snap,
    // Trigonometric (3)
    Sine,
    Cosine,
    Tangent,
}

impl VectorMathOp {
    pub const ALL: [VectorMathOp; 27] = [
        // Arithmetic
        Self::Add,
        Self::Sub,
        Self::Mul,
        Self::Div,
        Self::MultiplyAdd,
        Self::Scale,
        // Vector
        Self::CrossProduct,
        Self::DotProduct,
        Self::Project,
        Self::Reflect,
        Self::Refract,
        Self::Faceforward,
        Self::Distance,
        Self::Length,
        Self::Normalize,
        // Rounding
        Self::Absolute,
        Self::Minimum,
        Self::Maximum,
        Self::Floor,
        Self::Ceil,
        Self::Fract,
        Self::Modulo,
        Self::Wrap,
        Self::Snap,
        // Trigonometric
        Self::Sine,
        Self::Cosine,
        Self::Tangent,
    ];

    pub const GROUPS: &'static [(&'static str, &'static [VectorMathOp])] = &[
        (
            "Arithmetic",
            &[
                Self::Add,
                Self::Sub,
                Self::Mul,
                Self::Div,
                Self::MultiplyAdd,
                Self::Scale,
            ],
        ),
        (
            "Vector",
            &[
                Self::CrossProduct,
                Self::DotProduct,
                Self::Project,
                Self::Reflect,
                Self::Refract,
                Self::Faceforward,
                Self::Distance,
                Self::Length,
                Self::Normalize,
            ],
        ),
        (
            "Rounding",
            &[
                Self::Absolute,
                Self::Minimum,
                Self::Maximum,
                Self::Floor,
                Self::Ceil,
                Self::Fract,
                Self::Modulo,
                Self::Wrap,
                Self::Snap,
            ],
        ),
        (
            "Trigonometric",
            &[Self::Sine, Self::Cosine, Self::Tangent],
        ),
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::MultiplyAdd => "multiply_add",
            Self::Scale => "scale",
            Self::CrossProduct => "cross_product",
            Self::DotProduct => "dot_product",
            Self::Project => "project",
            Self::Reflect => "reflect",
            Self::Refract => "refract",
            Self::Faceforward => "faceforward",
            Self::Distance => "distance",
            Self::Length => "length",
            Self::Normalize => "normalize",
            Self::Absolute => "absolute",
            Self::Minimum => "minimum",
            Self::Maximum => "maximum",
            Self::Floor => "floor",
            Self::Ceil => "ceil",
            Self::Fract => "fract",
            Self::Modulo => "modulo",
            Self::Wrap => "wrap",
            Self::Snap => "snap",
            Self::Sine => "sine",
            Self::Cosine => "cosine",
            Self::Tangent => "tangent",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "add" => Some(Self::Add),
            "sub" | "subtract" => Some(Self::Sub),
            "mul" | "multiply" => Some(Self::Mul),
            "div" | "divide" => Some(Self::Div),
            "multiply_add" => Some(Self::MultiplyAdd),
            "scale" => Some(Self::Scale),
            "cross_product" | "cross" => Some(Self::CrossProduct),
            "dot_product" | "dot" => Some(Self::DotProduct),
            "project" => Some(Self::Project),
            "reflect" => Some(Self::Reflect),
            "refract" => Some(Self::Refract),
            "faceforward" | "face_forward" => Some(Self::Faceforward),
            "distance" => Some(Self::Distance),
            "length" => Some(Self::Length),
            "normalize" => Some(Self::Normalize),
            "absolute" | "abs" => Some(Self::Absolute),
            "minimum" | "min" => Some(Self::Minimum),
            "maximum" | "max" => Some(Self::Maximum),
            "floor" => Some(Self::Floor),
            "ceil" => Some(Self::Ceil),
            "fract" | "fraction" => Some(Self::Fract),
            "modulo" | "mod" => Some(Self::Modulo),
            "wrap" => Some(Self::Wrap),
            "snap" => Some(Self::Snap),
            "sine" | "sin" => Some(Self::Sine),
            "cosine" | "cos" => Some(Self::Cosine),
            "tangent" | "tan" => Some(Self::Tangent),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Sub => "Subtract",
            Self::Mul => "Multiply",
            Self::Div => "Divide",
            Self::MultiplyAdd => "Multiply Add",
            Self::Scale => "Scale",
            Self::CrossProduct => "Cross Product",
            Self::DotProduct => "Dot Product",
            Self::Project => "Project",
            Self::Reflect => "Reflect",
            Self::Refract => "Refract",
            Self::Faceforward => "Faceforward",
            Self::Distance => "Distance",
            Self::Length => "Length",
            Self::Normalize => "Normalize",
            Self::Absolute => "Absolute",
            Self::Minimum => "Minimum",
            Self::Maximum => "Maximum",
            Self::Floor => "Floor",
            Self::Ceil => "Ceil",
            Self::Fract => "Fraction",
            Self::Modulo => "Modulo",
            Self::Wrap => "Wrap",
            Self::Snap => "Snap",
            Self::Sine => "Sine",
            Self::Cosine => "Cosine",
            Self::Tangent => "Tangent",
        }
    }

    /// Number of vector inputs used (`1`, `2`, or `3`).
    pub const fn vector_arity(self) -> u8 {
        match self {
            Self::Length
            | Self::Normalize
            | Self::Scale
            | Self::Absolute
            | Self::Floor
            | Self::Ceil
            | Self::Fract
            | Self::Sine
            | Self::Cosine
            | Self::Tangent => 1,
            Self::MultiplyAdd | Self::Wrap | Self::Faceforward => 3,
            _ => 2,
        }
    }

    pub const fn uses_scale(self) -> bool {
        matches!(self, Self::Scale | Self::Refract)
    }

    pub const fn is_scalar_output(self) -> bool {
        matches!(self, Self::DotProduct | Self::Length | Self::Distance)
    }

    /// Display labels for `(vec_a, vec_b, vec_c, scale)`.
    pub const fn input_labels(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::MultiplyAdd => ("Vector", "Multiplier", "Addend", ""),
            Self::Scale => ("Vector", "", "", "Scale"),
            Self::Project => ("Vector", "Target", "", ""),
            Self::Reflect => ("Vector", "Normal", "", ""),
            Self::Refract => ("Incident", "Normal", "", "IOR"),
            Self::Faceforward => ("Vector", "Incident", "Reference", ""),
            Self::Wrap => ("Vector", "Max", "Min", ""),
            Self::Snap => ("Vector", "Increment", "", ""),
            _ if self.vector_arity() == 1 => ("Vector", "", "", ""),
            _ => ("A", "B", "", ""),
        }
    }

    pub fn eval_scalar(self, a: [f32; 3], b: [f32; 3]) -> f32 {
        let out = match self {
            Self::DotProduct => dot3(a, b),
            Self::Length => len3(a),
            Self::Distance => len3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]),
            _ => 0.0,
        };
        sanitize_finite(out)
    }

    pub fn eval_vec(self, a: [f32; 3], b: [f32; 3], c: [f32; 3], scale: f32) -> [f32; 3] {
        let raw = match self {
            Self::Add => [a[0] + b[0], a[1] + b[1], a[2] + b[2]],
            Self::Sub => [a[0] - b[0], a[1] - b[1], a[2] - b[2]],
            Self::Mul => [a[0] * b[0], a[1] * b[1], a[2] * b[2]],
            Self::Div => [
                safe_div(a[0], b[0]),
                safe_div(a[1], b[1]),
                safe_div(a[2], b[2]),
            ],
            Self::MultiplyAdd => [
                a[0] * b[0] + c[0],
                a[1] * b[1] + c[1],
                a[2] * b[2] + c[2],
            ],
            Self::Scale => [a[0] * scale, a[1] * scale, a[2] * scale],
            Self::CrossProduct => [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ],
            Self::DotProduct => {
                let d = dot3(a, b);
                [d, d, d]
            }
            Self::Project => {
                let denom = dot3(b, b);
                if denom > EPS {
                    let s = dot3(a, b) / denom;
                    [b[0] * s, b[1] * s, b[2] * s]
                } else {
                    [0.0, 0.0, 0.0]
                }
            }
            Self::Reflect => {
                let n = normalize3(b);
                let s = 2.0 * dot3(a, n);
                [a[0] - n[0] * s, a[1] - n[1] * s, a[2] - n[2] * s]
            }
            Self::Refract => {
                let n = normalize3(b);
                let ni = dot3(n, a);
                let k = 1.0 - scale * scale * (1.0 - ni * ni);
                if k < 0.0 {
                    [0.0, 0.0, 0.0]
                } else {
                    let f = scale * ni + k.sqrt();
                    [
                        scale * a[0] - f * n[0],
                        scale * a[1] - f * n[1],
                        scale * a[2] - f * n[2],
                    ]
                }
            }
            Self::Faceforward => {
                if dot3(b, c) < 0.0 {
                    a
                } else {
                    [-a[0], -a[1], -a[2]]
                }
            }
            Self::Distance => {
                let d = len3([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                [d, d, d]
            }
            Self::Length => {
                let l = len3(a);
                [l, l, l]
            }
            Self::Normalize => normalize3(a),
            Self::Absolute => [a[0].abs(), a[1].abs(), a[2].abs()],
            Self::Minimum => [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
            Self::Maximum => [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
            Self::Floor => [a[0].floor(), a[1].floor(), a[2].floor()],
            Self::Ceil => [a[0].ceil(), a[1].ceil(), a[2].ceil()],
            Self::Fract => [fract(a[0]), fract(a[1]), fract(a[2])],
            Self::Modulo => [
                safe_floored_mod(a[0], b[0]),
                safe_floored_mod(a[1], b[1]),
                safe_floored_mod(a[2], b[2]),
            ],
            Self::Wrap => [
                safe_wrap(a[0], b[0], c[0]),
                safe_wrap(a[1], b[1], c[1]),
                safe_wrap(a[2], b[2], c[2]),
            ],
            Self::Snap => [
                safe_snap(a[0], b[0]),
                safe_snap(a[1], b[1]),
                safe_snap(a[2], b[2]),
            ],
            Self::Sine => [a[0].sin(), a[1].sin(), a[2].sin()],
            Self::Cosine => [a[0].cos(), a[1].cos(), a[2].cos()],
            Self::Tangent => [a[0].tan(), a[1].tan(), a[2].tan()],
        };
        [
            sanitize_finite(raw[0]),
            sanitize_finite(raw[1]),
            sanitize_finite(raw[2]),
        ]
    }
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn len3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

#[inline]
fn normalize3(a: [f32; 3]) -> [f32; 3] {
    let l = len3(a);
    if l > EPS {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// Interpolation mode for [`super::node_payload::NodeKind::MapRange`] (Blender `node_shader_map_range.cc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MapRangeInterpolation {
    #[default]
    Linear,
    Stepped,
    SmoothStep,
    SmootherStep,
}

impl MapRangeInterpolation {
    pub const ALL: [MapRangeInterpolation; 4] = [
        Self::Linear,
        Self::Stepped,
        Self::SmoothStep,
        Self::SmootherStep,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Stepped => "stepped",
            Self::SmoothStep => "smoothstep",
            Self::SmootherStep => "smootherstep",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "linear" => Some(Self::Linear),
            "stepped" => Some(Self::Stepped),
            "smoothstep" | "smooth_step" => Some(Self::SmoothStep),
            "smootherstep" | "smoother_step" => Some(Self::SmootherStep),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Stepped => "Stepped Linear",
            Self::SmoothStep => "Smooth Step",
            Self::SmootherStep => "Smoother Step",
        }
    }

    pub const fn always_clamps(self) -> bool {
        matches!(self, Self::SmoothStep | Self::SmootherStep)
    }
}

/// Remaps `value` from `[from_min, from_max]` to `[to_min, to_max]` using Blender's Map Range rules.
#[allow(clippy::too_many_arguments)]
pub fn eval_map_range(
    interp: MapRangeInterpolation,
    clamp: bool,
    value: f32,
    from_min: f32,
    from_max: f32,
    to_min: f32,
    to_max: f32,
    steps: f32,
) -> f32 {
    let span = from_max - from_min;
    if span.abs() <= EPS {
        return 0.0;
    }
    let out = match interp {
        MapRangeInterpolation::Linear => {
            let mut f = (value - from_min) / span;
            if clamp {
                f = f.clamp(0.0, 1.0);
            }
            to_min + f * (to_max - to_min)
        }
        MapRangeInterpolation::Stepped => {
            let mut f = (value - from_min) / span;
            if clamp {
                f = f.clamp(0.0, 1.0);
            }
            let s = if steps > 0.0 {
                (f * (steps + 1.0)).floor() / steps
            } else {
                0.0
            };
            let s = if clamp { s.clamp(0.0, 1.0) } else { s };
            to_min + s * (to_max - to_min)
        }
        MapRangeInterpolation::SmoothStep => {
            let t = ((value - from_min) / span).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t);
            to_min + s * (to_max - to_min)
        }
        MapRangeInterpolation::SmootherStep => {
            let t = ((value - from_min) / span).clamp(0.0, 1.0);
            let s = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
            to_min + s * (to_max - to_min)
        }
    };
    sanitize_finite(out)
}

/// Clamping mode for [`super::node_payload::NodeKind::Clamp`] (Blender `node_shader_clamp.cc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ClampMode {
    #[default]
    MinMax,
    Range,
}

impl ClampMode {
    pub const ALL: [ClampMode; 2] = [Self::MinMax, Self::Range];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MinMax => "min_max",
            Self::Range => "range",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "min_max" | "minmax" => Some(Self::MinMax),
            "range" => Some(Self::Range),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MinMax => "Min Max",
            Self::Range => "Range",
        }
    }
}

/// Constrains `value` between `min` and `max` using Blender's Clamp node modes.
pub fn eval_clamp(mode: ClampMode, value: f32, min: f32, max: f32) -> f32 {
    let out = match mode {
        ClampMode::MinMax => value.max(min).min(max),
        ClampMode::Range => {
            let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
            value.clamp(lo, hi)
        }
    };
    sanitize_finite(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn math_op_all_matches_groups_and_roundtrips_str() {
        let grouped_count: usize = MathOp::GROUPS.iter().map(|(_, ops)| ops.len()).sum();
        assert_eq!(grouped_count, MathOp::ALL.len());
        for op in MathOp::ALL {
            assert_eq!(MathOp::parse(op.as_str()), Some(op));
        }
        assert_eq!(MathOp::parse("subtract"), Some(MathOp::Sub));
        assert_eq!(MathOp::parse("multiply"), Some(MathOp::Mul));
        assert_eq!(MathOp::parse("divide"), Some(MathOp::Div));
        assert_eq!(MathOp::parse("log"), Some(MathOp::Logarithm));
        assert_eq!(MathOp::parse("sin"), Some(MathOp::Sine));
        assert_eq!(MathOp::parse("ping_pong"), Some(MathOp::PingPong));
    }

    #[test]
    fn math_op_eval_edge_cases() {
        assert!(approx(MathOp::Div.eval(5.0, 0.0), 0.0));
        assert!(approx(MathOp::MultiplyAdd.eval3(2.0, 3.0, 4.0, false), 10.0));
        assert!(approx(MathOp::MultiplyAdd.eval3(2.0, 3.0, 4.0, true), 1.0));
        assert!(approx(MathOp::Power.eval(2.0, 3.0), 8.0));
        assert!(approx(MathOp::Power.eval(-2.0, 0.5), 0.0));
        assert!(approx(MathOp::Logarithm.eval(8.0, 2.0), 3.0));
        assert!(approx(MathOp::Logarithm.eval(8.0, 1.0), 0.0));
        assert!(approx(MathOp::Sqrt.eval(-4.0, 0.0), 0.0));
        assert!(approx(MathOp::InverseSqrt.eval(4.0, 0.0), 0.5));
        assert!(approx(MathOp::Compare.eval3(1.0, 1.05, 0.1, false), 1.0));
        assert!(approx(MathOp::Compare.eval3(1.0, 1.2, 0.1, false), 0.0));
        assert!(MathOp::SmoothMin.eval3(0.5, 0.5, 0.4, false) < 0.5);
        assert!(MathOp::SmoothMax.eval3(0.5, 0.5, 0.4, false) > 0.5);
        assert!(approx(MathOp::Modulo.eval(-0.5, 1.0), -0.5));
        assert!(approx(MathOp::FlooredModulo.eval(-0.5, 1.0), 0.5));
        assert!(approx(MathOp::Wrap.eval3(1.25, 1.0, 0.0, false), 0.25));
        assert!(approx(MathOp::Snap.eval(1.7, 0.5), 1.5));
        assert!(approx(MathOp::PingPong.eval(1.3, 1.0), 0.7));
        assert!(approx(MathOp::Sine.eval(std::f32::consts::FRAC_PI_2, 0.0), 1.0));
        assert!(approx(MathOp::Arcsine.eval(2.0, 0.0), 0.0));
        assert!(approx(MathOp::ToDegrees.eval(std::f32::consts::PI, 0.0), 180.0));
    }

    #[test]
    fn vector_math_ops_and_roundtrips() {
        let grouped_count: usize = VectorMathOp::GROUPS.iter().map(|(_, ops)| ops.len()).sum();
        assert_eq!(grouped_count, VectorMathOp::ALL.len());
        for op in VectorMathOp::ALL {
            assert_eq!(VectorMathOp::parse(op.as_str()), Some(op));
        }

        let cross = VectorMathOp::CrossProduct.eval_vec([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3], 1.0);
        assert!(approx(cross[2], 1.0));
        assert!(approx(VectorMathOp::DotProduct.eval_scalar([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]), 1.0));
        assert!(approx(VectorMathOp::Length.eval_scalar([3.0, 4.0, 0.0], [0.0; 3]), 5.0));
        assert!(approx(VectorMathOp::Distance.eval_scalar([1.0, 2.0, 3.0], [4.0, 6.0, 3.0]), 5.0));

        let n = VectorMathOp::Normalize.eval_vec([0.0, 3.0, 4.0], [0.0; 3], [0.0; 3], 1.0);
        assert!(approx(n[1], 0.6) && approx(n[2], 0.8));

        let r = VectorMathOp::Reflect.eval_vec([1.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3], 1.0);
        assert!(approx(r[0], 1.0) && approx(r[1], 1.0));

        let ff = VectorMathOp::Faceforward.eval_vec([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 1.0);
        assert!(approx(ff[2], -1.0));

        let proj = VectorMathOp::Project.eval_vec([2.0, 3.0, 0.0], [1.0, 0.0, 0.0], [0.0; 3], 1.0);
        assert!(approx(proj[0], 2.0) && approx(proj[1], 0.0));

        let refr = VectorMathOp::Refract.eval_vec([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [0.0; 3], 1.0);
        assert!(approx(refr[2], -1.0));

        let scaled = VectorMathOp::Scale.eval_vec([1.0, 2.0, 3.0], [0.0; 3], [0.0; 3], 2.0);
        assert!(approx(scaled[0], 2.0) && approx(scaled[1], 4.0) && approx(scaled[2], 6.0));
    }

    #[test]
    fn map_range_and_clamp_modes() {
        assert!(approx(
            eval_map_range(MapRangeInterpolation::Linear, false, 1.5, 0.0, 1.0, 0.0, 10.0, 4.0),
            15.0
        ));
        assert!(approx(
            eval_map_range(MapRangeInterpolation::Linear, true, 1.5, 0.0, 1.0, 0.0, 10.0, 4.0),
            10.0
        ));
        assert!(approx(
            eval_map_range(MapRangeInterpolation::Linear, true, 0.5, 2.0, 2.0, 0.0, 1.0, 4.0),
            0.0
        ));
        assert!(approx(
            eval_map_range(MapRangeInterpolation::SmoothStep, false, 0.5, 0.0, 1.0, 0.0, 1.0, 4.0),
            0.5
        ));
        assert!(approx(
            eval_map_range(MapRangeInterpolation::SmootherStep, false, 2.0, 0.0, 1.0, 0.0, 1.0, 4.0),
            1.0
        ));
        assert!(approx(
            eval_map_range(MapRangeInterpolation::Stepped, true, 0.49, 0.0, 1.0, 0.0, 1.0, 4.0),
            0.5
        ));

        assert!(approx(eval_clamp(ClampMode::MinMax, 0.5, 0.2, 0.8), 0.5));
        assert!(approx(eval_clamp(ClampMode::MinMax, 0.1, 0.2, 0.8), 0.2));
        assert!(approx(eval_clamp(ClampMode::MinMax, 0.9, 0.2, 0.8), 0.8));
        assert!(approx(eval_clamp(ClampMode::Range, 0.5, 0.8, 0.2), 0.5));
        assert!(approx(eval_clamp(ClampMode::Range, 0.1, 0.8, 0.2), 0.2));
        assert!(approx(eval_clamp(ClampMode::Range, 0.9, 0.8, 0.2), 0.8));
    }

    #[test]
    fn vector_space_labels_are_math_only() {
        assert_eq!(VectorSpace::Unit.label(), "0..1");
        assert_eq!(VectorSpace::Signed.label(), "-1..1");
        assert_eq!(VectorSpace::parse("color"), Some(VectorSpace::Unit));
        assert_eq!(VectorSpace::parse("normal"), Some(VectorSpace::Signed));
    }

    #[test]
    fn vector_math_accepts_vec2_and_image_and_evaluates_lightweight() {
        use crate::data::node_payload::{NodeParams, NodePayload, VectorXyMode};
        use crate::data::nodes::{input_accepts, node_socket_defs, SocketDir, SocketKey, SocketType};
        use crate::math::Transform2D;
        use crate::{Document, ScalarValue};

        let vmath_add = NodeParams::VectorMath {
            op: VectorMathOp::Add,
            space: VectorSpace::Unit,
            a: [0.0, 0.0, 0.0],
            b: [3.0, 4.0, 5.0],
            c: [0.0, 0.0, 0.0],
            scale: 1.0,
        };
        let defs = node_socket_defs(&vmath_add);
        let vec_a = defs
            .iter()
            .find(|d| d.key == SocketKey::VECTOR_A && d.dir == SocketDir::In)
            .expect("vec_a input");
        assert!(input_accepts(SocketType::Vec2, vec_a));
        assert!(input_accepts(SocketType::Image, vec_a));
        assert!(!input_accepts(SocketType::Number, vec_a));
        assert!(defs
            .iter()
            .any(|d| d.key == SocketKey::VECTOR && d.dir == SocketDir::Out && d.ty == SocketType::Vec2));
        assert!(defs
            .iter()
            .any(|d| d.key == SocketKey::IMAGE && d.dir == SocketDir::Out && d.ty == SocketType::Image));

        let mut doc = Document::new();
        let src_xy = doc
            .add_node(
                "XY",
                NodePayload::from_params(
                    NodeParams::VectorXy {
                        mode: VectorXyMode::Combine,
                        x: 3.0,
                        y: 4.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add xy");
        let vm_len = doc
            .add_node(
                "Len",
                NodePayload::from_params(
                    NodeParams::VectorMath {
                        op: VectorMathOp::Length,
                        space: VectorSpace::Unit,
                        a: [0.0; 3],
                        b: [0.0; 3],
                        c: [0.0; 3],
                        scale: 1.0,
                    },
                    false,
                ),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add len");
        doc.connect(src_xy, SocketKey::VECTOR, vm_len, SocketKey::VECTOR_A)
            .expect("connect vec2 to length");
        assert_eq!(
            doc.eval_lightweight_output(vm_len, SocketKey::RESULT),
            Some(ScalarValue::Number(5.0))
        );

        let vm_add = doc
            .add_node(
                "Add",
                NodePayload::from_params(vmath_add, false),
                Transform2D::IDENTITY,
                None,
            )
            .expect("add vm_add");
        doc.connect(src_xy, SocketKey::VECTOR, vm_add, SocketKey::VECTOR_A)
            .expect("connect vec2 to add");
        assert_eq!(
            doc.eval_lightweight_output(vm_add, SocketKey::VECTOR),
            Some(ScalarValue::Vec2(6.0, 8.0))
        );
    }
}
