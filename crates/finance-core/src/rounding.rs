use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};

/// Explicit rounding policy. There is no default applied silently:
/// every conversion call site names the policy it uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundingPolicy {
    /// Banker's rounding (ties to even). Recommended default for ledgers.
    HalfEven,
    /// Ties away from zero (what most people expect by hand).
    HalfAwayFromZero,
    /// Truncate toward zero.
    TowardZero,
}

impl RoundingPolicy {
    pub(crate) fn strategy(self) -> RoundingStrategy {
        match self {
            Self::HalfEven => RoundingStrategy::MidpointNearestEven,
            Self::HalfAwayFromZero => RoundingStrategy::MidpointAwayFromZero,
            Self::TowardZero => RoundingStrategy::ToZero,
        }
    }
}
