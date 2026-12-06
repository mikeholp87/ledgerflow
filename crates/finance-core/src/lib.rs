//! Exact financial primitives: currencies, money, explicit rounding.
//! No floating point is used for authoritative values.

mod currency;
mod error;
mod money;
mod rounding;

pub use currency::Currency;
pub use error::MoneyError;
pub use money::Money;
pub use rounding::RoundingPolicy;
pub use rust_decimal::Decimal;
