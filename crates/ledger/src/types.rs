use crate::error::{invalid, LedgerError, Result};
use finance_core::{Currency, Decimal, Money};
use serde::{Deserialize, Serialize};
use time::{macros::format_description, Date};

pub type AccountId = i64;
pub type EntryId = i64;

/// Parse and normalise a `YYYY-MM-DD` date. Rejects impossible dates.
pub fn parse_date(s: &str) -> Result<Date> {
    Date::parse(s.trim(), format_description!("[year]-[month]-[day]"))
        .map_err(|_| LedgerError::Validation(format!("invalid date {s:?}, expected YYYY-MM-DD")))
}

pub fn check_date(s: &str) -> Result<String> {
    let d = parse_date(s)?;
    Ok(format!(
        "{:04}-{:02}-{:02}",
        d.year(),
        u8::from(d.month()),
        d.day()
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    Asset,
    Liability,
    Equity,
    Income,
    Expense,
}
impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Liability => "liability",
            Self::Equity => "equity",
            Self::Income => "income",
            Self::Expense => "expense",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "asset" => Self::Asset,
            "liability" => Self::Liability,
            "equity" => Self::Equity,
            "income" => Self::Income,
            "expense" => Self::Expense,
            _ => return invalid(format!("unknown account kind {s:?}")),
        })
    }
    pub fn is_real(self) -> bool {
        matches!(self, Self::Asset | Self::Liability)
    }
}

/// Subtypes allowed for real (asset/liability) accounts.
pub const ASSET_SUBTYPES: &[&str] = &[
    "checking",
    "savings",
    "cash",
    "e_wallet",
    "wise",
    "paypal",
    "investment",
    "brokerage",
    "retirement",
    "crypto",
    "property",
    "other_asset",
    "business",
];
pub const LIABILITY_SUBTYPES: &[&str] = &[
    "credit_card",
    "mortgage",
    "personal_loan",
    "vehicle_loan",
    "other_liability",
];
/// Subtypes counted as spendable "available cash".
pub const CASH_SUBTYPES: &[&str] = &["checking", "savings", "cash", "e_wallet", "wise", "paypal"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Income,
    Expense,
    Transfer,
    Opening,
    Adjustment,
    Refund,
    LoanPayment,
    Reversal,
}
impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Income => "income",
            Self::Expense => "expense",
            Self::Transfer => "transfer",
            Self::Opening => "opening",
            Self::Adjustment => "adjustment",
            Self::Refund => "refund",
            Self::LoanPayment => "loan_payment",
            Self::Reversal => "reversal",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "income" => Self::Income,
            "expense" => Self::Expense,
            "transfer" => Self::Transfer,
            "opening" => Self::Opening,
            "adjustment" => Self::Adjustment,
            "refund" => Self::Refund,
            "loan_payment" => Self::LoanPayment,
            "reversal" => Self::Reversal,
            _ => return invalid(format!("unknown entry kind {s:?}")),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Pending,
    Cleared,
    Reconciled,
}
impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Cleared => "cleared",
            Self::Reconciled => "reconciled",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "pending" => Self::Pending,
            "cleared" => Self::Cleared,
            "reconciled" => Self::Reconciled,
            _ => return invalid(format!("unknown status {s:?}")),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    #[default]
    Personal,
    Business,
}
impl Classification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Business => "business",
        }
    }
}

/// One side of a journal entry. `amount` is signed: debit positive, credit negative.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPosting {
    pub account_id: AccountId,
    pub amount: Money,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub status: Status,
}

/// Fully-specified balanced entry (the lowest-level write API).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewEntry {
    pub date: String,
    pub posted_date: Option<String>,
    pub kind: EntryKind,
    pub payee: Option<String>,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub reference: String,
    pub exchange_rate: Option<Decimal>,
    #[serde(default)]
    pub classification: Classification,
    #[serde(default)]
    pub tags: Vec<String>,
    pub postings: Vec<NewPosting>,
}

/// Fields shared by every high-level transaction request.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Meta {
    pub date: String,
    pub posted_date: Option<String>,
    pub payee: Option<String>,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub reference: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub classification: Classification,
    #[serde(default)]
    pub status: Status,
}

impl Meta {
    pub(crate) fn into_entry(
        self,
        kind: EntryKind,
        exchange_rate: Option<Decimal>,
        postings: Vec<NewPosting>,
    ) -> NewEntry {
        NewEntry {
            date: self.date,
            posted_date: self.posted_date,
            kind,
            payee: self.payee,
            memo: self.memo,
            reference: self.reference,
            exchange_rate,
            classification: self.classification,
            tags: self.tags,
            postings,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Split {
    pub category_id: AccountId,
    /// Positive amount in the transaction currency.
    pub amount: Money,
    #[serde(default)]
    pub memo: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Account {
    pub id: AccountId,
    pub uuid: String,
    pub kind: AccountKind,
    pub subtype: String,
    pub name: String,
    pub parent_id: Option<AccountId>,
    pub currency: Option<Currency>,
    pub institution: String,
    pub masked_number: String,
    pub credit_limit: Option<Money>,
    pub interest_rate: Option<Decimal>,
    pub notes: String,
    pub icon: String,
    pub color: String,
    pub group_name: String,
    pub is_system: bool,
    pub is_archived: bool,
    pub include_in_budget: bool,
    pub include_in_networth: bool,
}
