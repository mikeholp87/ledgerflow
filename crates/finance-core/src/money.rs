use crate::{currency::Currency, error::MoneyError, rounding::RoundingPolicy};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// Exact monetary amount: integer minor units plus a validated currency.
///
/// Invariants: no floating point anywhere; every operation is checked and
/// returns `Err` on overflow or currency mismatch; any rounding is explicit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Money {
    currency: Currency,
    minor: i64,
}

fn pow10(exp: u32) -> Result<Decimal, MoneyError> {
    10i64
        .checked_pow(exp)
        .map(Decimal::from)
        .ok_or(MoneyError::Overflow)
}

impl Money {
    pub const fn new(currency: Currency, minor: i64) -> Self {
        Self { currency, minor }
    }

    pub const fn zero(currency: Currency) -> Self {
        Self { currency, minor: 0 }
    }

    pub const fn currency(&self) -> Currency {
        self.currency
    }

    pub const fn minor(&self) -> i64 {
        self.minor
    }

    pub const fn is_zero(&self) -> bool {
        self.minor == 0
    }

    /// Amount in major units as an exact decimal (e.g. 12345 USD -> 123.45).
    pub fn to_decimal(&self) -> Decimal {
        Decimal::new(self.minor, self.currency.exponent())
    }

    /// Build from a decimal in major units, rounding explicitly to the
    /// currency's minor unit.
    pub fn from_decimal(
        currency: Currency,
        major: Decimal,
        policy: RoundingPolicy,
    ) -> Result<Self, MoneyError> {
        let scaled = major
            .checked_mul(pow10(currency.exponent())?)
            .ok_or(MoneyError::Overflow)?;
        let rounded = scaled.round_dp_with_strategy(0, policy.strategy());
        let minor = i64::try_from(rounded).map_err(|_| MoneyError::Overflow)?;
        Ok(Self { currency, minor })
    }

    /// Parse a plain decimal string ("-1234.56"). Never rounds: input with more
    /// fractional digits than the currency allows is rejected. No thousands
    /// separators; locale handling belongs to the UI/import layers.
    pub fn parse(currency: Currency, s: &str) -> Result<Self, MoneyError> {
        let t = s.trim();
        if t.is_empty() || t.contains(['e', 'E', ',', '_', ' ']) {
            return Err(MoneyError::InvalidAmount(s.to_string()));
        }
        let d = Decimal::from_str(t).map_err(|_| MoneyError::InvalidAmount(s.to_string()))?;
        if d.normalize().scale() > currency.exponent() {
            return Err(MoneyError::TooPrecise {
                exponent: currency.exponent(),
            });
        }
        Self::from_decimal(currency, d, RoundingPolicy::TowardZero)
    }

    fn same_currency(&self, other: &Self) -> Result<(), MoneyError> {
        if self.currency == other.currency {
            Ok(())
        } else {
            Err(MoneyError::CurrencyMismatch {
                left: self.currency.code().into(),
                right: other.currency.code().into(),
            })
        }
    }

    pub fn checked_add(self, other: Self) -> Result<Self, MoneyError> {
        self.same_currency(&other)?;
        let minor = self
            .minor
            .checked_add(other.minor)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self { minor, ..self })
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, MoneyError> {
        self.same_currency(&other)?;
        let minor = self
            .minor
            .checked_sub(other.minor)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self { minor, ..self })
    }

    pub fn checked_neg(self) -> Result<Self, MoneyError> {
        let minor = self.minor.checked_neg().ok_or(MoneyError::Overflow)?;
        Ok(Self { minor, ..self })
    }

    /// Multiply by an exact decimal factor (tax rate, percentage, ...),
    /// rounding to the minor unit with the given policy.
    pub fn checked_mul_decimal(
        self,
        factor: Decimal,
        policy: RoundingPolicy,
    ) -> Result<Self, MoneyError> {
        let major = self
            .to_decimal()
            .checked_mul(factor)
            .ok_or(MoneyError::Overflow)?;
        Self::from_decimal(self.currency, major, policy)
    }

    /// Convert to another currency with an explicit positive rate
    /// (1 unit of `self.currency` = `rate` units of `to`).
    pub fn convert(
        self,
        to: Currency,
        rate: Decimal,
        policy: RoundingPolicy,
    ) -> Result<Self, MoneyError> {
        if rate <= Decimal::ZERO {
            return Err(MoneyError::InvalidRate);
        }
        let major = self
            .to_decimal()
            .checked_mul(rate)
            .ok_or(MoneyError::Overflow)?;
        Self::from_decimal(to, major, policy)
    }

    /// Split into parts proportional to `weights`, distributing remainder
    /// minor units one at a time so parts always sum exactly to `self`.
    pub fn allocate(self, weights: &[u32]) -> Result<Vec<Self>, MoneyError> {
        let total: i128 = weights.iter().map(|w| i128::from(*w)).sum();
        if total == 0 {
            return Err(MoneyError::InvalidAmount("weights sum to zero".into()));
        }
        let amount = i128::from(self.minor);
        let mut parts: Vec<i128> = weights
            .iter()
            .map(|w| amount * i128::from(*w) / total)
            .collect();
        let mut rest = amount - parts.iter().sum::<i128>();
        let step: i128 = if rest >= 0 { 1 } else { -1 };
        for (p, w) in parts.iter_mut().zip(weights) {
            if rest == 0 {
                break;
            }
            if *w > 0 {
                *p += step;
                rest -= step;
            }
        }
        parts
            .into_iter()
            .map(|p| i64::try_from(p).map(|m| Self::new(self.currency, m)))
            .collect::<Result<_, _>>()
            .map_err(|_| MoneyError::Overflow)
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.to_decimal(), self.currency)
    }
}
impl fmt::Debug for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Money({self})")
    }
}

/// Wire format: `{"currency":"USD","minor":"12345"}`. `minor` is a string so
/// JavaScript never loses precision above 2^53.
#[derive(Serialize, Deserialize)]
struct Wire {
    currency: Currency,
    minor: String,
}

impl Serialize for Money {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Wire {
            currency: self.currency,
            minor: self.minor.to_string(),
        }
        .serialize(s)
    }
}
impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = Wire::deserialize(d)?;
        let minor = w.minor.parse::<i64>().map_err(serde::de::Error::custom)?;
        Ok(Self::new(w.currency, minor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn usd() -> Currency {
        Currency::new("USD").unwrap()
    }
    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn parse_and_display() {
        assert_eq!(Money::parse(usd(), "1234.5").unwrap().minor(), 123_450);
        assert_eq!(Money::parse(usd(), "-0.07").unwrap().minor(), -7);
        assert_eq!(Money::new(usd(), 123_450).to_string(), "1234.50 USD");
        let jpy = Currency::new("JPY").unwrap();
        assert_eq!(Money::parse(jpy, "500").unwrap().minor(), 500);
        let kwd = Currency::new("KWD").unwrap();
        assert_eq!(Money::parse(kwd, "1.234").unwrap().minor(), 1234);
    }

    #[test]
    fn parse_rejects_silent_rounding_and_junk() {
        assert_eq!(
            Money::parse(usd(), "1.005"),
            Err(MoneyError::TooPrecise { exponent: 2 })
        );
        assert!(Money::parse(Currency::new("JPY").unwrap(), "1.5").is_err());
        for bad in ["", "abc", "1,000.00", "1e3", "1 000", "--1", "NaN"] {
            assert!(Money::parse(usd(), bad).is_err(), "{bad}");
        }
        // trailing zeros beyond exponent are exact, so allowed
        assert_eq!(Money::parse(usd(), "1.500").unwrap().minor(), 150);
    }

    #[test]
    fn overflow_and_mismatch_detected() {
        let max = Money::new(usd(), i64::MAX);
        assert_eq!(
            max.checked_add(Money::new(usd(), 1)),
            Err(MoneyError::Overflow)
        );
        assert_eq!(
            Money::new(usd(), i64::MIN).checked_neg(),
            Err(MoneyError::Overflow)
        );
        let eur = Money::new(Currency::new("EUR").unwrap(), 1);
        assert!(matches!(
            Money::new(usd(), 1).checked_add(eur),
            Err(MoneyError::CurrencyMismatch { .. })
        ));
    }

    #[test]
    fn rounding_policies() {
        let m = Money::new(usd(), 1005); // 10.05
        let half = d("0.5");
        // 10.05 * 0.5 = 5.025 -> tie
        assert_eq!(
            m.checked_mul_decimal(half, RoundingPolicy::HalfEven)
                .unwrap()
                .minor(),
            502
        );
        assert_eq!(
            m.checked_mul_decimal(half, RoundingPolicy::HalfAwayFromZero)
                .unwrap()
                .minor(),
            503
        );
        assert_eq!(
            m.checked_mul_decimal(half, RoundingPolicy::TowardZero)
                .unwrap()
                .minor(),
            502
        );
    }

    #[test]
    fn convert_usd_to_thb() {
        let thb = Currency::new("THB").unwrap();
        // $1,000.00 at 35.4217 = 35,421.70 THB
        let out = Money::new(usd(), 100_000)
            .convert(thb, d("35.4217"), RoundingPolicy::HalfEven)
            .unwrap();
        assert_eq!(out.minor(), 3_542_170);
        assert_eq!(
            Money::new(usd(), 1).convert(thb, d("0"), RoundingPolicy::HalfEven),
            Err(MoneyError::InvalidRate)
        );
    }

    #[test]
    fn allocate_is_exact() {
        let parts = Money::new(usd(), 100).allocate(&[1, 1, 1]).unwrap();
        let minors: Vec<_> = parts.iter().map(Money::minor).collect();
        assert_eq!(minors, vec![34, 33, 33]);
        let neg = Money::new(usd(), -100).allocate(&[1, 1, 1]).unwrap();
        assert_eq!(neg.iter().map(Money::minor).sum::<i64>(), -100);
        assert!(Money::new(usd(), 5).allocate(&[0, 0]).is_err());
    }

    #[test]
    fn serde_wire_format() {
        let m = Money::new(usd(), i64::MAX);
        let j = serde_json::to_string(&m).unwrap();
        assert_eq!(j, r#"{"currency":"USD","minor":"9223372036854775807"}"#);
        assert_eq!(serde_json::from_str::<Money>(&j).unwrap(), m);
        assert!(serde_json::from_str::<Money>(r#"{"currency":"USD","minor":"1.5"}"#).is_err());
    }

    proptest! {
        #[test]
        fn display_parse_roundtrip(minor in any::<i64>(), cur in prop::sample::select(vec!["USD","JPY","KWD","THB"])) {
            let c = Currency::new(cur).unwrap();
            let m = Money::new(c, minor);
            let s = m.to_decimal().to_string();
            prop_assert_eq!(Money::parse(c, &s).unwrap(), m);
        }

        #[test]
        fn add_matches_i128_and_never_wraps(a in any::<i64>(), b in any::<i64>()) {
            let r = Money::new(usd(), a).checked_add(Money::new(usd(), b));
            let wide = i128::from(a) + i128::from(b);
            match i64::try_from(wide) {
                Ok(v) => prop_assert_eq!(r.unwrap().minor(), v),
                Err(_) => prop_assert_eq!(r, Err(MoneyError::Overflow)),
            }
        }

        #[test]
        fn allocate_sums_exactly(minor in -1_000_000_000i64..1_000_000_000, w in prop::collection::vec(0u32..1000, 1..8)) {
            prop_assume!(w.iter().any(|x| *x > 0));
            let parts = Money::new(usd(), minor).allocate(&w).unwrap();
            prop_assert_eq!(parts.iter().map(Money::minor).sum::<i64>(), minor);
            prop_assert_eq!(parts.len(), w.len());
        }

        #[test]
        fn identity_conversion_is_lossless(minor in -1_000_000_000_000i64..1_000_000_000_000) {
            let m = Money::new(usd(), minor);
            let out = m.convert(usd(), Decimal::ONE, RoundingPolicy::HalfEven).unwrap();
            prop_assert_eq!(out, m);
        }
    }
}
