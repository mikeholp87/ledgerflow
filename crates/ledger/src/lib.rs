//! Double-entry ledger engine. All financial writes and derived figures live here.
//!
//! Conventions: amounts are signed minor units, debit positive / credit negative;
//! each journal entry balances to zero within every currency it touches.

pub mod accountant;
pub mod accounts;
pub mod balances;
pub mod budget;
pub mod business;
pub mod business_reports;
pub mod dateutil;
pub mod demo;
mod error;
pub mod forecast;
pub mod goals;
pub mod import;
pub mod investments;
pub mod invoicing;
pub mod journal;
pub mod loans;
pub mod rates;
pub mod reconcile;
pub mod recurring;
pub mod register;
pub mod reports;
pub mod retirement;
pub mod rules;
pub mod tx;
mod types;
pub mod valuation;
pub mod xlsx;

pub use error::{LedgerError, Result};
pub use types::*;
