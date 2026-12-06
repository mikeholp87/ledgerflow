use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MoneyError {
    #[error("unknown or invalid currency code: {0:?}")]
    InvalidCurrency(String),
    #[error("currency mismatch: {left} vs {right}")]
    CurrencyMismatch { left: String, right: String },
    #[error("arithmetic overflow")]
    Overflow,
    #[error("invalid amount: {0}")]
    InvalidAmount(String),
    #[error("amount has more than {exponent} decimal places for this currency")]
    TooPrecise { exponent: u32 },
    #[error("exchange rate must be positive")]
    InvalidRate,
}
