//! Double-entry ledger engine. All financial writes and derived figures live here.
//!
//! Conventions: amounts are signed minor units, debit positive / credit negative;
//! each journal entry balances to zero within every currency it touches.

pub mod accounts;
pub mod balances;
pub mod budget;
pub mod dateutil;
pub mod demo;
mod error;
pub mod journal;
pub mod rates;
pub mod recurring;
pub mod register;
pub mod tx;
mod types;

pub use error::{LedgerError, Result};
pub use types::*;
