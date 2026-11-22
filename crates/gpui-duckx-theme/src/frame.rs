//! Frame System (DESIGN.md §3): radius · padding · gap, and the Nested Curves rule
//! `R_outer = R_inner + padding_outer`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The three surface tiers. Tiers always nest Large → Medium → Small.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameTier {
    Large,
    Medium,
    Small,
}

impl FrameTier {
    pub const ALL: [FrameTier; 3] = [FrameTier::Large, FrameTier::Medium, FrameTier::Small];

    pub fn label(self) -> &'static str {
        match self {
            FrameTier::Large => "Large",
            FrameTier::Medium => "Medium",
            FrameTier::Small => "Small",
        }
    }

    /// The tier a child surface of this tier must use (`None` for Small).
    pub fn inner(self) -> Option<FrameTier> {
        match self {
            FrameTier::Large => Some(FrameTier::Medium),
            FrameTier::Medium => Some(FrameTier::Small),
            FrameTier::Small => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameSpec {
    pub radius: f32,
    pub padding: f32,
}

/// The four independent rule inputs of the Global Frame System (DESIGN.md §3).
///
/// `medium.radius` and `large.radius` are always derived from these four values
/// using Nested Curves (`R_outer = R_inner + padding`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameRuleInputs {
    pub small_radius: f32,
    pub medium_padding: f32,
    pub large_padding: f32,
    pub radius_min: f32,
}

impl Default for FrameRuleInputs {
    fn default() -> Self {
        Self {
            small_radius: 6.0,
            medium_padding: 4.0,
            large_padding: 8.0,
            radius_min: 2.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameTokens {
    pub large: FrameSpec,
    pub medium: FrameSpec,
    pub small: FrameSpec,
    /// Floor for anything smaller than a Small Frame (handles, indicators, thumbs).
    pub radius_min: f32,
}

impl Default for FrameTokens {
    fn default() -> Self {
        Self {
            large: FrameSpec {
                radius: 18.0,
                padding: 8.0,
            },
            medium: FrameSpec {
                radius: 10.0,
                padding: 4.0,
            },
            small: FrameSpec {
                radius: 6.0,
                padding: 0.0,
            },
            radius_min: 2.0,
        }
    }
}

/// A broken Nested Curves relation or an out-of-range value.
#[derive(Clone, Debug, PartialEq)]
pub enum FrameViolation {
    /// `outer.radius` should equal `inner.radius + outer.padding`.
    NestedCurve {
        outer: FrameTier,
        inner: FrameTier,
        expected: f32,
        actual: f32,
    },
    /// Small radius fell below `radius_min`.
    BelowMinimum {
        tier: FrameTier,
        radius: f32,
        min: f32,
    },
    Negative {
        token: &'static str,
        value: f32,
    },
}

impl fmt::Display for FrameViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameViolation::NestedCurve {
                outer,
                inner,
                expected,
                actual,
            } => write!(
                f,
                "{} radius is {actual} but should be {expected} ({} radius + {} padding)",
                outer.label(),
                inner.label(),
                outer.label()
            ),
            FrameViolation::BelowMinimum { tier, radius, min } => {
                write!(
                    f,
                    "{} radius {radius} is below radius_min {min}",
                    tier.label()
                )
            }
            FrameViolation::Negative { token, value } => {
                write!(f, "{token} must not be negative (got {value})")
            }
        }
    }
}

const EPS: f32 = 0.01;

impl FrameTokens {
    pub fn spec(&self, tier: FrameTier) -> FrameSpec {
        match tier {
            FrameTier::Large => self.large,
            FrameTier::Medium => self.medium,
            FrameTier::Small => self.small,
        }
    }

    pub fn radius(&self, tier: FrameTier) -> f32 {
        self.spec(tier).radius
    }

    pub fn padding(&self, tier: FrameTier) -> f32 {
        self.spec(tier).padding
    }

    /// Gap between children = padding of the frame they sit in (rule 2).
    /// Small Frames have no padding; content inside them uses the Medium padding.
    pub fn gap(&self, tier: FrameTier) -> f32 {
        match tier {
            FrameTier::Large => self.large.padding,
            FrameTier::Medium | FrameTier::Small => self.medium.padding,
        }
    }

    pub fn validate(&self) -> Vec<FrameViolation> {
        let mut out = Vec::new();
        let checks: [(&'static str, f32); 7] = [
            ("frame.large.radius", self.large.radius),
            ("frame.large.padding", self.large.padding),
            ("frame.medium.radius", self.medium.radius),
            ("frame.medium.padding", self.medium.padding),
            ("frame.small.radius", self.small.radius),
            ("frame.small.padding", self.small.padding),
            ("frame.radius_min", self.radius_min),
        ];
        for (token, value) in checks {
            if value < 0.0 {
                out.push(FrameViolation::Negative { token, value });
            }
        }
        for outer in [FrameTier::Large, FrameTier::Medium] {
            let inner = outer.inner().expect("Large/Medium have an inner tier");
            let expected = self.radius(inner) + self.padding(outer);
            let actual = self.radius(outer);
            if (expected - actual).abs() > EPS {
                out.push(FrameViolation::NestedCurve {
                    outer,
                    inner,
                    expected,
                    actual,
                });
            }
        }
        if self.small.radius + EPS < self.radius_min {
            out.push(FrameViolation::BelowMinimum {
                tier: FrameTier::Small,
                radius: self.small.radius,
                min: self.radius_min,
            });
        }
        out
    }

    pub fn is_valid(&self) -> bool {
        self.validate().is_empty()
    }

    /// Returns a copy whose Medium/Large radii are re-derived from the Small radius
    /// and the paddings, so the Nested Curves rule always holds.
    pub fn derived_from_small(&self) -> Self {
        let mut t = *self;
        t.small.radius = t.small.radius.max(t.radius_min);
        t.medium.radius = t.small.radius + t.medium.padding;
        t.large.radius = t.medium.radius + t.large.padding;
        t
    }

    /// Derives a complete, valid `FrameTokens` from the four Global Frame System rule inputs.
    pub fn from_rules(inputs: FrameRuleInputs) -> Self {
        let radius_min = inputs.radius_min.max(0.0);
        let medium_padding = inputs.medium_padding.max(0.0);
        let large_padding = inputs.large_padding.max(0.0);
        let small_radius = inputs.small_radius.max(0.0).max(radius_min);
        let medium_radius = small_radius + medium_padding;
        let large_radius = medium_radius + large_padding;
        Self {
            large: FrameSpec {
                radius: large_radius,
                padding: large_padding,
            },
            medium: FrameSpec {
                radius: medium_radius,
                padding: medium_padding,
            },
            small: FrameSpec {
                radius: small_radius,
                padding: 0.0,
            },
            radius_min,
        }
    }

    /// Reads the four independent rule inputs from this `FrameTokens`.
    pub fn rules(&self) -> FrameRuleInputs {
        FrameRuleInputs {
            small_radius: self.small.radius,
            medium_padding: self.medium.padding,
            large_padding: self.large.padding,
            radius_min: self.radius_min,
        }
    }

    /// Replaces the rule inputs and re-derives `medium.radius` and `large.radius`.
    pub fn set_rules(&mut self, inputs: FrameRuleInputs) {
        *self = Self::from_rules(inputs);
    }

    pub fn set_small_radius(&mut self, radius: f32) {
        let mut r = self.rules();
        r.small_radius = radius;
        self.set_rules(r);
    }

    pub fn set_medium_padding(&mut self, padding: f32) {
        let mut r = self.rules();
        r.medium_padding = padding;
        self.set_rules(r);
    }

    pub fn set_large_padding(&mut self, padding: f32) {
        let mut r = self.rules();
        r.large_padding = padding;
        self.set_rules(r);
    }

    pub fn set_radius_min(&mut self, radius_min: f32) {
        let mut r = self.rules();
        r.radius_min = radius_min;
        self.set_rules(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_nested_curves() {
        assert!(FrameTokens::default().is_valid());
    }

    #[test]
    fn detects_broken_curve() {
        let mut t = FrameTokens::default();
        t.large.radius = 20.0;
        let v = t.validate();
        assert_eq!(v.len(), 1);
        assert!(matches!(
            v[0],
            FrameViolation::NestedCurve {
                outer: FrameTier::Large,
                ..
            }
        ));
        assert!(t.derived_from_small().is_valid());
    }

    #[test]
    fn gap_equals_container_padding() {
        let t = FrameTokens::default();
        assert_eq!(t.gap(FrameTier::Large), 8.0);
        assert_eq!(t.gap(FrameTier::Medium), 4.0);
        assert_eq!(t.gap(FrameTier::Small), 4.0);
    }

    #[test]
    fn from_rules_derives_valid_nested_curves() {
        let rules = FrameRuleInputs {
            small_radius: 8.0,
            medium_padding: 5.0,
            large_padding: 10.0,
            radius_min: 3.0,
        };
        let t = FrameTokens::from_rules(rules);
        assert!(t.is_valid());
        assert_eq!(t.small.radius, 8.0);
        assert_eq!(t.small.padding, 0.0);
        assert_eq!(t.medium.radius, 13.0);
        assert_eq!(t.medium.padding, 5.0);
        assert_eq!(t.large.radius, 23.0);
        assert_eq!(t.large.padding, 10.0);
        assert_eq!(t.radius_min, 3.0);
        assert_eq!(t.rules(), rules);
    }

    #[test]
    fn rule_mutators_clamp_and_rederive() {
        let mut t = FrameTokens::default();
        t.set_small_radius(1.0); // clamped up to radius_min (2.0)
        assert!(t.is_valid());
        assert_eq!(t.small.radius, 2.0);
        assert_eq!(t.medium.radius, 6.0);
        assert_eq!(t.large.radius, 14.0);

        t.set_medium_padding(6.0);
        assert!(t.is_valid());
        assert_eq!(t.medium.radius, 8.0);
        assert_eq!(t.large.radius, 16.0);

        t.set_large_padding(12.0);
        assert!(t.is_valid());
        assert_eq!(t.large.radius, 20.0);

        t.set_radius_min(5.0);
        assert!(t.is_valid());
        assert_eq!(t.small.radius, 5.0);
        assert_eq!(t.medium.radius, 11.0);
        assert_eq!(t.large.radius, 23.0);

        // Negative inputs clamp to >= 0.0.
        t.set_rules(FrameRuleInputs {
            small_radius: -4.0,
            medium_padding: -2.0,
            large_padding: -3.0,
            radius_min: -1.0,
        });
        assert!(t.is_valid());
        assert_eq!(t.radius_min, 0.0);
        assert_eq!(t.small.radius, 0.0);
        assert_eq!(t.medium.padding, 0.0);
        assert_eq!(t.large.padding, 0.0);
    }
}
