//! Statement parsers: CSV, OFX/QFX (SGML and XML) and QIF.
//!
//! Pure functions over bytes. No database, no filesystem, no network. Every
//! amount is parsed exactly into `Money` (never rounded: extra decimals are an
//! error), every date into `YYYY-MM-DD` (dates carry no time zone). Bad rows
//! are reported in `errors` and excluded; they never abort the whole file and
//! are never silently guessed.

mod amount;
mod csv_import;
mod ofx;
mod qif;
mod text;

pub use amount::{parse_amount, parse_date, AmountStyle, DateFormat};
pub use csv_import::{csv_inspect, parse_csv, AmountCols, CsvMapping, CsvPreview};
pub use ofx::parse_ofx;
pub use qif::parse_qif;
pub use text::decode_text;

use finance_core::{Currency, Money};
use serde::Serialize;
use thiserror::Error;

pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_ROWS: usize = 100_000;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("{0}")]
    Invalid(String),
}
pub type Result<T> = std::result::Result<T, ImportError>;
pub(crate) fn bad<T>(m: impl Into<String>) -> Result<T> {
    Err(ImportError::Invalid(m.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Csv,
    Ofx,
    Qfx,
    Qif,
}
impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Ofx => "ofx",
            Self::Qfx => "qfx",
            Self::Qif => "qif",
        }
    }
}

/// Guess the format from the file name, confirmed against the content.
pub fn detect_format(file_name: &str, bytes: &[u8]) -> Result<Format> {
    if bytes.len() > MAX_FILE_BYTES {
        return bad(format!(
            "file is larger than {} MiB",
            MAX_FILE_BYTES / 1024 / 1024
        ));
    }
    let ext = file_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let head = decode_text(bytes.get(..bytes.len().min(4096)).unwrap_or(&[]))?;
    let up = head.to_ascii_uppercase();
    if up.contains("<OFX") || up.contains("OFXHEADER") {
        return Ok(if ext == "qfx" {
            Format::Qfx
        } else {
            Format::Ofx
        });
    }
    if head.trim_start().starts_with('!') && up.contains("!TYPE") {
        return Ok(Format::Qif);
    }
    match ext.as_str() {
        "csv" | "txt" | "tsv" => Ok(Format::Csv),
        "ofx" | "qfx" | "qif" => bad(format!(
            "this .{ext} file does not look like a valid {} statement",
            ext.to_ascii_uppercase()
        )),
        _ => bad("unsupported file type; use CSV, OFX, QFX or QIF"),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParsedSplit {
    pub category_hint: String,
    pub memo: String,
    pub amount: Money,
}

/// One statement line. `amount` is signed from the account's point of view:
/// positive = balance increases (deposit / refund), negative = balance decreases.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParsedTx {
    pub row_no: usize,
    pub date: String,
    pub amount: Money,
    pub payee: String,
    pub memo: String,
    /// Institution-assigned transaction id (OFX FITID or a mapped CSV column).
    pub external_id: Option<String>,
    pub check_number: String,
    pub category_hint: Option<String>,
    /// Name of another account (QIF `L[Account]`).
    pub transfer_hint: Option<String>,
    pub splits: Vec<ParsedSplit>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RowError {
    pub row_no: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParsedStatement {
    pub format: Format,
    /// Statement currency when the file states one (OFX CURDEF).
    pub currency: Option<Currency>,
    /// Masked account reference from the file (last 4 characters only).
    pub account_ref: String,
    pub bank_id: String,
    pub account_type: String,
    pub ledger_balance: Option<Money>,
    pub balance_date: Option<String>,
    pub transactions: Vec<ParsedTx>,
    pub errors: Vec<RowError>,
    pub warnings: Vec<String>,
}

impl ParsedStatement {
    pub(crate) fn new(format: Format) -> Self {
        Self {
            format,
            currency: None,
            account_ref: String::new(),
            bank_id: String::new(),
            account_type: String::new(),
            ledger_balance: None,
            balance_date: None,
            transactions: vec![],
            errors: vec![],
            warnings: vec![],
        }
    }
}

pub(crate) fn mask(s: &str) -> String {
    let t: Vec<char> = s.trim().chars().collect();
    if t.is_empty() {
        return String::new();
    }
    let tail: String = t.iter().rev().take(4).rev().collect();
    format!("••••{tail}")
}
