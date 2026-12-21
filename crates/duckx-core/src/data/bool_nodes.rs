//! Blender-inspired boolean, logic, and comparison node operations.
//!
//! Used by [`super::node_payload::NodeKind::Boolean`], [`super::node_payload::NodeKind::Logic`]
//! (Boolean Math), and [`super::node_payload::NodeKind::Compare`].

use super::nodes::SocketType;

/// Default floating-point tolerance for `Equal` / `NotEqual` comparisons.
pub const DEFAULT_COMPARE_EPSILON: f32 = 1e-4;
/// Minimum allowed epsilon.
pub const MIN_COMPARE_EPSILON: f32 = 0.0;
/// Maximum allowed epsilon.
pub const MAX_COMPARE_EPSILON: f32 = 10_000.0;

/// Sanitizes a compare epsilon value into a finite range `[0, 10_000]`.
pub fn sanitize_compare_epsilon(epsilon: f32) -> f32 {
    if epsilon.is_finite() {
        epsilon.clamp(MIN_COMPARE_EPSILON, MAX_COMPARE_EPSILON)
    } else {
        DEFAULT_COMPARE_EPSILON
    }
}

/// Boolean operator for [`super::node_payload::NodeKind::Logic`] (Blender Boolean Math).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogicOp {
    #[default]
    And,
    Or,
    Not,
    Nand,
    Nor,
    Xnor,
    Xor,
    Imply,
    Nimply,
}

impl LogicOp {
    pub const ALL: [LogicOp; 9] = [
        LogicOp::And,
        LogicOp::Or,
        LogicOp::Not,
        LogicOp::Nand,
        LogicOp::Nor,
        LogicOp::Xnor,
        LogicOp::Xor,
        LogicOp::Imply,
        LogicOp::Nimply,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
            Self::Not => "not",
            Self::Nand => "nand",
            Self::Nor => "nor",
            Self::Xnor => "xnor",
            Self::Xor => "xor",
            Self::Imply => "imply",
            Self::Nimply => "nimply",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "not" => Some(Self::Not),
            "nand" => Some(Self::Nand),
            "nor" => Some(Self::Nor),
            "xnor" | "equal" => Some(Self::Xnor),
            "xor" | "not_equal" => Some(Self::Xor),
            "imply" => Some(Self::Imply),
            "nimply" | "subtract" => Some(Self::Nimply),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
            Self::Not => "NOT",
            Self::Nand => "NAND",
            Self::Nor => "NOR",
            Self::Xnor => "XNOR (Equal)",
            Self::Xor => "XOR (Not Equal)",
            Self::Imply => "IMPLY",
            Self::Nimply => "NIMPLY (Subtract)",
        }
    }

    pub const fn arity(self) -> u8 {
        match self {
            Self::Not => 1,
            _ => 2,
        }
    }

    pub const fn eval(self, a: bool, b: bool) -> bool {
        match self {
            Self::And => a && b,
            Self::Or => a || b,
            Self::Not => !a,
            Self::Nand => !(a && b),
            Self::Nor => !(a || b),
            Self::Xnor => a == b,
            Self::Xor => a != b,
            Self::Imply => !a || b,
            Self::Nimply => a && !b,
        }
    }
}

/// Data type compared by [`super::node_payload::NodeKind::Compare`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompareDataType {
    #[default]
    Number,
    Vec2,
    Color,
    Text,
}

impl CompareDataType {
    pub const ALL: [CompareDataType; 4] = [
        CompareDataType::Number,
        CompareDataType::Vec2,
        CompareDataType::Color,
        CompareDataType::Text,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Vec2 => "vec2",
            Self::Color => "color",
            Self::Text => "text",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "number" | "float" => Some(Self::Number),
            "vec2" | "vector" => Some(Self::Vec2),
            "color" => Some(Self::Color),
            "text" | "string" => Some(Self::Text),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::Vec2 => "Vector",
            Self::Color => "Color",
            Self::Text => "Text",
        }
    }

    pub const fn socket_type(self) -> SocketType {
        match self {
            Self::Number => SocketType::Number,
            Self::Vec2 => SocketType::Vec2,
            Self::Color => SocketType::Color,
            Self::Text => SocketType::Text,
        }
    }
}

/// Comparison operator for [`super::node_payload::NodeKind::Compare`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompareOp {
    LessThan,
    LessEqual,
    #[default]
    GreaterThan,
    GreaterEqual,
    Equal,
    NotEqual,
}

impl CompareOp {
    pub const ALL: [CompareOp; 6] = [
        CompareOp::LessThan,
        CompareOp::LessEqual,
        CompareOp::GreaterThan,
        CompareOp::GreaterEqual,
        CompareOp::Equal,
        CompareOp::NotEqual,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LessThan => "less_than",
            Self::LessEqual => "less_equal",
            Self::GreaterThan => "greater_than",
            Self::GreaterEqual => "greater_equal",
            Self::Equal => "equal",
            Self::NotEqual => "not_equal",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "less_than" | "lt" | "<" => Some(Self::LessThan),
            "less_equal" | "le" | "lte" | "<=" => Some(Self::LessEqual),
            "greater_than" | "gt" | ">" => Some(Self::GreaterThan),
            "greater_equal" | "ge" | "gte" | ">=" => Some(Self::GreaterEqual),
            "equal" | "eq" | "==" => Some(Self::Equal),
            "not_equal" | "ne" | "neq" | "!=" => Some(Self::NotEqual),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LessThan => "Less Than (<)",
            Self::LessEqual => "Less or Equal (<=)",
            Self::GreaterThan => "Greater Than (>)",
            Self::GreaterEqual => "Greater or Equal (>=)",
            Self::Equal => "Equal (==)",
            Self::NotEqual => "Not Equal (!=)",
        }
    }

    pub const fn uses_epsilon(self, data_type: CompareDataType) -> bool {
        matches!(self, Self::Equal | Self::NotEqual)
            && matches!(
                data_type,
                CompareDataType::Number | CompareDataType::Vec2 | CompareDataType::Color
            )
    }
}

/// Vector reduction mode for [`super::node_payload::NodeKind::Compare`] when `data_type == Vec2`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompareVecMode {
    #[default]
    ElementWise,
    Length,
    Average,
}

impl CompareVecMode {
    pub const ALL: [CompareVecMode; 3] = [
        CompareVecMode::ElementWise,
        CompareVecMode::Length,
        CompareVecMode::Average,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ElementWise => "element_wise",
            Self::Length => "length",
            Self::Average => "average",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "element_wise" | "element" => Some(Self::ElementWise),
            "length" => Some(Self::Length),
            "average" => Some(Self::Average),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ElementWise => "Element-wise",
            Self::Length => "Length",
            Self::Average => "Average",
        }
    }
}

/// Evaluates a numeric comparison using `epsilon` for `Equal` / `NotEqual`.
pub fn eval_compare_number(op: CompareOp, a: f32, b: f32, epsilon: f32) -> bool {
    let eps = sanitize_compare_epsilon(epsilon);
    match op {
        CompareOp::LessThan => a < b,
        CompareOp::LessEqual => a <= b,
        CompareOp::GreaterThan => a > b,
        CompareOp::GreaterEqual => a >= b,
        CompareOp::Equal => (a - b).abs() <= eps,
        CompareOp::NotEqual => (a - b).abs() > eps,
    }
}

/// Evaluates a 2D vector comparison using `vec_mode` and `epsilon`.
pub fn eval_compare_vec2(
    op: CompareOp,
    vec_mode: CompareVecMode,
    a: (f32, f32),
    b: (f32, f32),
    epsilon: f32,
) -> bool {
    let eps = sanitize_compare_epsilon(epsilon);
    match vec_mode {
        CompareVecMode::ElementWise => match op {
            CompareOp::LessThan => a.0 < b.0 && a.1 < b.1,
            CompareOp::LessEqual => a.0 <= b.0 && a.1 <= b.1,
            CompareOp::GreaterThan => a.0 > b.0 && a.1 > b.1,
            CompareOp::GreaterEqual => a.0 >= b.0 && a.1 >= b.1,
            CompareOp::Equal => (a.0 - b.0).abs() <= eps && (a.1 - b.1).abs() <= eps,
            CompareOp::NotEqual => !((a.0 - b.0).abs() <= eps && (a.1 - b.1).abs() <= eps),
        },
        CompareVecMode::Length => {
            eval_compare_number(op, a.0.hypot(a.1), b.0.hypot(b.1), eps)
        }
        CompareVecMode::Average => {
            eval_compare_number(op, (a.0 + a.1) * 0.5, (b.0 + b.1) * 0.5, eps)
        }
    }
}

#[inline]
fn color_luminance(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Evaluates an RGBA color comparison (max channel delta for equality, Rec.709 luminance for ordering).
pub fn eval_compare_color(op: CompareOp, a: [f32; 4], b: [f32; 4], epsilon: f32) -> bool {
    let eps = sanitize_compare_epsilon(epsilon);
    let max_delta = (a[0] - b[0])
        .abs()
        .max((a[1] - b[1]).abs())
        .max((a[2] - b[2]).abs())
        .max((a[3] - b[3]).abs());
    match op {
        CompareOp::Equal => max_delta <= eps,
        CompareOp::NotEqual => max_delta > eps,
        _ => eval_compare_number(op, color_luminance(a), color_luminance(b), eps),
    }
}

/// Evaluates an exact or lexicographic text comparison.
pub fn eval_compare_text(op: CompareOp, a: &str, b: &str) -> bool {
    match op {
        CompareOp::LessThan => a < b,
        CompareOp::LessEqual => a <= b,
        CompareOp::GreaterThan => a > b,
        CompareOp::GreaterEqual => a >= b,
        CompareOp::Equal => a == b,
        CompareOp::NotEqual => a != b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logic_op_truth_tables() {
        let cases = [
            (false, false),
            (false, true),
            (true, false),
            (true, true),
        ];
        let expected: &[(LogicOp, [bool; 4])] = &[
            (LogicOp::And, [false, false, false, true]),
            (LogicOp::Or, [false, true, true, true]),
            (LogicOp::Not, [true, true, false, false]),
            (LogicOp::Nand, [true, true, true, false]),
            (LogicOp::Nor, [true, false, false, false]),
            (LogicOp::Xnor, [true, false, false, true]),
            (LogicOp::Xor, [false, true, true, false]),
            (LogicOp::Imply, [true, true, false, true]),
            (LogicOp::Nimply, [false, false, true, false]),
        ];
        assert_eq!(expected.len(), LogicOp::ALL.len());
        for (op, table) in expected {
            for (idx, &(a, b)) in cases.iter().enumerate() {
                assert_eq!(
                    op.eval(a, b),
                    table[idx],
                    "{op:?}({a}, {b}) expected {}",
                    table[idx]
                );
            }
            assert_eq!(LogicOp::parse(op.as_str()), Some(*op));
        }
        assert_eq!(LogicOp::Not.arity(), 1);
        assert_eq!(LogicOp::And.arity(), 2);
        assert_eq!(LogicOp::parse("equal"), Some(LogicOp::Xnor));
        assert_eq!(LogicOp::parse("not_equal"), Some(LogicOp::Xor));
        assert_eq!(LogicOp::parse("subtract"), Some(LogicOp::Nimply));
    }

    #[test]
    fn compare_number_vec_color_and_text() {
        assert!(eval_compare_number(CompareOp::LessThan, 1.0, 2.0, 0.0));
        assert!(eval_compare_number(CompareOp::LessEqual, 2.0, 2.0, 0.0));
        assert!(eval_compare_number(CompareOp::GreaterThan, 3.0, 2.0, 0.0));
        assert!(eval_compare_number(CompareOp::GreaterEqual, 2.0, 2.0, 0.0));
        assert!(eval_compare_number(CompareOp::Equal, 1.0, 1.0005, 0.001));
        assert!(eval_compare_number(CompareOp::NotEqual, 1.0, 1.01, 0.001));

        // Vec2 element-wise
        assert!(eval_compare_vec2(
            CompareOp::GreaterThan,
            CompareVecMode::ElementWise,
            (2.0, 3.0),
            (1.0, 2.0),
            0.0
        ));
        assert!(!eval_compare_vec2(
            CompareOp::GreaterThan,
            CompareVecMode::ElementWise,
            (2.0, 1.0),
            (1.0, 2.0),
            0.0
        ));
        assert!(eval_compare_vec2(
            CompareOp::Equal,
            CompareVecMode::ElementWise,
            (1.0, 2.0),
            (1.0001, 2.0001),
            0.001
        ));
        assert!(eval_compare_vec2(
            CompareOp::NotEqual,
            CompareVecMode::ElementWise,
            (1.0, 2.0),
            (1.0, 2.1),
            0.001
        ));

        // Vec2 length & average
        assert!(eval_compare_vec2(
            CompareOp::Equal,
            CompareVecMode::Length,
            (3.0, 4.0),
            (5.0, 0.0),
            1e-4
        ));
        assert!(eval_compare_vec2(
            CompareOp::GreaterThan,
            CompareVecMode::Average,
            (4.0, 6.0),
            (2.0, 4.0),
            0.0
        ));

        // Color
        let white = [1.0, 1.0, 1.0, 1.0];
        let near_white = [0.9995, 1.0, 1.0, 1.0];
        let black = [0.0, 0.0, 0.0, 1.0];
        assert!(eval_compare_color(CompareOp::Equal, white, near_white, 0.001));
        assert!(eval_compare_color(CompareOp::NotEqual, white, black, 0.001));
        assert!(eval_compare_color(CompareOp::GreaterThan, white, black, 0.0));
        assert!(eval_compare_color(CompareOp::LessThan, black, white, 0.0));

        // Text
        assert!(eval_compare_text(CompareOp::Equal, "duck", "duck"));
        assert!(eval_compare_text(CompareOp::NotEqual, "duck", "goose"));
        assert!(eval_compare_text(CompareOp::LessThan, "apple", "banana"));
        assert!(eval_compare_text(CompareOp::GreaterEqual, "b", "b"));

        // Epsilon visibility rules
        assert!(CompareOp::Equal.uses_epsilon(CompareDataType::Number));
        assert!(CompareOp::NotEqual.uses_epsilon(CompareDataType::Vec2));
        assert!(CompareOp::Equal.uses_epsilon(CompareDataType::Color));
        assert!(!CompareOp::Equal.uses_epsilon(CompareDataType::Text));
        assert!(!CompareOp::GreaterThan.uses_epsilon(CompareDataType::Number));
    }
}
