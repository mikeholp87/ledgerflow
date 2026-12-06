use finance_core::MoneyError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("{0}")]
    Validation(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("entry does not balance in {currency}: off by {diff_minor} minor units")]
    Unbalanced { currency: String, diff_minor: i64 },
    #[error("{0}")]
    Protected(String),
    #[error(transparent)]
    Money(#[from] MoneyError),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Vault(#[from] database::DbError),
}

pub type Result<T> = std::result::Result<T, LedgerError>;

pub(crate) fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(LedgerError::Validation(msg.into()))
}
