use crate::error::MoneyError;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// (ISO 4217 code, minor-unit exponent). Subset of ISO 4217 covering the
/// currencies the app supports; extend deliberately, never accept free text.
const TABLE: &[(&str, u32)] = &[
    ("USD", 2),
    ("EUR", 2),
    ("GBP", 2),
    ("THB", 2),
    ("CAD", 2),
    ("AUD", 2),
    ("JPY", 0),
    ("SGD", 2),
    ("HKD", 2),
    ("CHF", 2),
    ("CNY", 2),
    ("KRW", 0),
    ("INR", 2),
    ("MXN", 2),
    ("BRL", 2),
    ("NZD", 2),
    ("SEK", 2),
    ("NOK", 2),
    ("DKK", 2),
    ("PLN", 2),
    ("CZK", 2),
    ("HUF", 2),
    ("ILS", 2),
    ("AED", 2),
    ("SAR", 2),
    ("ZAR", 2),
    ("TRY", 2),
    ("PHP", 2),
    ("IDR", 2),
    ("MYR", 2),
    ("VND", 0),
    ("CLP", 0),
    ("ISK", 0),
    ("TWD", 2),
    ("KWD", 3),
    ("BHD", 3),
    ("OMR", 3),
    ("JOD", 3),
    ("TND", 3),
];

/// Validated ISO 4217 currency. Copy-cheap; invalid codes are unrepresentable.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Currency {
    code: [u8; 3],
    exponent: u8,
}

impl Currency {
    pub fn new(code: &str) -> Result<Self, MoneyError> {
        let upper = code.trim().to_ascii_uppercase();
        TABLE
            .iter()
            .find(|(c, _)| *c == upper)
            .map(|(c, e)| {
                let b = c.as_bytes();
                Self {
                    code: [
                        b.first().copied().unwrap_or(b'?'),
                        b.get(1).copied().unwrap_or(b'?'),
                        b.get(2).copied().unwrap_or(b'?'),
                    ],
                    exponent: *e as u8,
                }
            })
            .ok_or_else(|| MoneyError::InvalidCurrency(code.to_string()))
    }

    pub fn code(&self) -> &str {
        // Invariant: bytes come from the ASCII table above.
        std::str::from_utf8(&self.code).unwrap_or("???")
    }

    /// Number of minor-unit decimal places (0, 2 or 3).
    pub fn exponent(&self) -> u32 {
        u32::from(self.exponent)
    }

    pub fn supported() -> impl Iterator<Item = &'static str> {
        TABLE.iter().map(|(c, _)| *c)
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Currency({})", self.code())
    }
}
impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl FromStr for Currency {
    type Err = MoneyError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}
impl Serialize for Currency {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}
impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::new(&s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponents() {
        assert_eq!(Currency::new("USD").unwrap().exponent(), 2);
        assert_eq!(Currency::new("jpy").unwrap().exponent(), 0);
        assert_eq!(Currency::new("KWD").unwrap().exponent(), 3);
        assert_eq!(Currency::new("THB").unwrap().code(), "THB");
    }

    #[test]
    fn rejects_invalid() {
        for bad in ["", "US", "USDD", "XXX", "12$", "usd1"] {
            assert!(Currency::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn required_currencies_present() {
        for c in [
            "USD", "THB", "EUR", "GBP", "CAD", "AUD", "JPY", "SGD", "HKD", "CHF",
        ] {
            assert!(Currency::new(c).is_ok(), "{c}");
        }
    }

    #[test]
    fn serde_roundtrip_and_validation() {
        let c = Currency::new("EUR").unwrap();
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(j, "\"EUR\"");
        assert_eq!(serde_json::from_str::<Currency>(&j).unwrap(), c);
        assert!(serde_json::from_str::<Currency>("\"ZZZ\"").is_err());
    }
}
