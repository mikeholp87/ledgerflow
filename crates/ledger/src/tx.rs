//! High-level transaction builders. Each produces a balanced `NewEntry` and
//! posts it atomically. Sign convention: debit positive, credit negative.
//!
//! income:        debit  account,   credit income categories
//! expense:       credit account,   debit  expense categories
//! refund:        debit  account,   credit expense categories
//! transfer:      credit from,      debit  to          (card payments are transfers)
//! loan payment:  credit from,      debit  loan (principal) + expense (interest/fees)
//! fx transfer:   per-currency legs balanced through the Currency Trading account

use crate::accounts::{get_account, system_account};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::post_entry;
use crate::types::*;
use finance_core::{Decimal, Money};
use rusqlite::Connection;
use serde::Deserialize;

fn pos(account_id: AccountId, amount: Money, memo: &str, status: Status) -> NewPosting {
    NewPosting {
        account_id,
        amount,
        memo: memo.to_string(),
        status,
    }
}

fn require_real(conn: &Connection, id: AccountId) -> Result<Account> {
    let a = get_account(conn, id)?;
    if !a.kind.is_real() {
        return invalid(format!(
            "\"{}\" is not an asset or liability account",
            a.name
        ));
    }
    Ok(a)
}

fn require_positive(m: Money, what: &str) -> Result<()> {
    if m.minor() <= 0 {
        return invalid(format!("{what} must be greater than zero"));
    }
    Ok(())
}

fn split_total(
    conn: &Connection,
    account: &Account,
    splits: &[Split],
    want: AccountKind,
) -> Result<Money> {
    let cur = account
        .currency
        .ok_or_else(|| LedgerError::Validation("account has no currency".into()))?;
    if splits.is_empty() {
        return invalid("add at least one category line");
    }
    let mut total = Money::zero(cur);
    for s in splits {
        require_positive(s.amount, "split amount")?;
        if s.amount.currency() != cur {
            return invalid(format!(
                "split amounts must be in {cur}, the account currency"
            ));
        }
        let cat = get_account(conn, s.category_id)?;
        if cat.kind != want {
            return invalid(format!(
                "category \"{}\" must be an {} category",
                cat.name,
                want.as_str()
            ));
        }
        total = total.checked_add(s.amount)?;
    }
    Ok(total)
}

#[derive(Debug, Clone, Deserialize)]
pub struct CategorizedTx {
    pub meta: Meta,
    pub account_id: AccountId,
    pub splits: Vec<Split>,
}

pub(crate) fn build_categorized(
    conn: &Connection,
    r: &CategorizedTx,
    kind: EntryKind,
) -> Result<NewEntry> {
    let (want, account_gets_debit) = match kind {
        EntryKind::Expense => (AccountKind::Expense, false),
        EntryKind::Income => (AccountKind::Income, true),
        EntryKind::Refund => (AccountKind::Expense, true),
        _ => return invalid("not a categorized transaction kind"),
    };
    let acct = require_real(conn, r.account_id)?;
    let total = split_total(conn, &acct, &r.splits, want)?;
    let st = r.meta.status;
    let acct_amount = if account_gets_debit {
        total
    } else {
        total.checked_neg()?
    };
    let mut postings = vec![pos(r.account_id, acct_amount, "", st)];
    for s in &r.splits {
        let a = if account_gets_debit {
            s.amount.checked_neg()?
        } else {
            s.amount
        };
        postings.push(pos(s.category_id, a, &s.memo, Status::Pending));
    }
    Ok(r.meta.clone().into_entry(kind, None, postings))
}

/// Replace an existing categorized entry through the same builder used to create it.
pub fn update_categorized(
    conn: &mut Connection,
    id: EntryId,
    r: &CategorizedTx,
    kind: EntryKind,
    reason: &str,
) -> Result<()> {
    let e = build_categorized(conn, r, kind)?;
    crate::journal::replace_entry(conn, id, &e, reason)
}

pub fn update_transfer(
    conn: &mut Connection,
    id: EntryId,
    r: &TransferTx,
    reason: &str,
) -> Result<()> {
    let e = build_transfer(conn, r)?;
    crate::journal::replace_entry(conn, id, &e, reason)
}

fn categorized(conn: &mut Connection, r: &CategorizedTx, kind: EntryKind) -> Result<EntryId> {
    let e = build_categorized(conn, r, kind)?;
    post_entry(conn, &e)
}

pub fn record_expense(conn: &mut Connection, r: &CategorizedTx) -> Result<EntryId> {
    categorized(conn, r, EntryKind::Expense)
}
pub fn record_income(conn: &mut Connection, r: &CategorizedTx) -> Result<EntryId> {
    categorized(conn, r, EntryKind::Income)
}
/// Money back from a merchant: reduces the expense category (never counts as income).
pub fn record_refund(conn: &mut Connection, r: &CategorizedTx) -> Result<EntryId> {
    categorized(conn, r, EntryKind::Refund)
}

#[derive(Debug, Clone, Deserialize)]
pub struct TransferTx {
    pub meta: Meta,
    pub from_account: AccountId,
    pub to_account: AccountId,
    pub amount: Money,
}

pub(crate) fn build_transfer(conn: &Connection, r: &TransferTx) -> Result<NewEntry> {
    if r.from_account == r.to_account {
        return invalid("choose two different accounts");
    }
    require_positive(r.amount, "transfer amount")?;
    let (a, b) = (
        require_real(conn, r.from_account)?,
        require_real(conn, r.to_account)?,
    );
    if a.currency != Some(r.amount.currency()) || b.currency != Some(r.amount.currency()) {
        return invalid("accounts and amount must share one currency; use a currency transfer for cross-currency moves");
    }
    let st = r.meta.status;
    let postings = vec![
        pos(r.from_account, r.amount.checked_neg()?, "", st),
        pos(r.to_account, r.amount, "", st),
    ];
    Ok(r.meta
        .clone()
        .into_entry(EntryKind::Transfer, None, postings))
}

/// Same-currency transfer: one event, two postings. Never touches income/expense.
pub fn record_transfer(conn: &mut Connection, r: &TransferTx) -> Result<EntryId> {
    let e = build_transfer(conn, r)?;
    post_entry(conn, &e)
}

#[derive(Debug, Clone, Deserialize)]
pub struct FxTransferTx {
    pub meta: Meta,
    pub from_account: AccountId,
    pub to_account: AccountId,
    /// Amount leaving the source (source currency, positive).
    pub sent: Money,
    /// Amount actually arriving at the destination (destination currency, positive).
    pub received: Money,
    /// Explicit fee, in either account's currency; recorded exactly once as an expense.
    pub fee: Option<Money>,
    /// Quoted rate if known; otherwise the effective rate received/sent is stored.
    pub rate: Option<Decimal>,
}

pub fn record_fx_transfer(conn: &mut Connection, r: &FxTransferTx) -> Result<EntryId> {
    require_positive(r.sent, "sent amount")?;
    require_positive(r.received, "received amount")?;
    let (from, to) = (
        require_real(conn, r.from_account)?,
        require_real(conn, r.to_account)?,
    );
    if r.from_account == r.to_account || from.currency == to.currency {
        return invalid("a currency transfer needs two accounts in different currencies");
    }
    if from.currency != Some(r.sent.currency()) || to.currency != Some(r.received.currency()) {
        return invalid(
            "sent must be in the source currency and received in the destination currency",
        );
    }
    let trading = system_account(conn, "trading")?;
    let st = r.meta.status;
    let mut p = vec![
        pos(r.from_account, r.sent.checked_neg()?, "", st),
        pos(trading, r.sent, "currency leg", Status::Pending),
        pos(
            trading,
            r.received.checked_neg()?,
            "currency leg",
            Status::Pending,
        ),
        pos(r.to_account, r.received, "", st),
    ];
    if let Some(fee) = r.fee.filter(|f| !f.is_zero()) {
        require_positive(fee, "fee")?;
        let payer = if Some(fee.currency()) == from.currency {
            r.from_account
        } else if Some(fee.currency()) == to.currency {
            r.to_account
        } else {
            return invalid("fee must be in the source or destination currency");
        };
        let fees = system_account(conn, "interest_fees")?;
        p.push(pos(payer, fee.checked_neg()?, "transfer fee", st));
        p.push(pos(fees, fee, "transfer fee", Status::Pending));
    }
    let rate = match r.rate {
        Some(x) if x > Decimal::ZERO => x,
        Some(_) => return Err(finance_core::MoneyError::InvalidRate.into()),
        None => r
            .received
            .to_decimal()
            .checked_div(r.sent.to_decimal())
            .ok_or_else(|| LedgerError::Validation("cannot compute rate".into()))?
            .round_dp(10),
    };
    post_entry(
        conn,
        &r.meta
            .clone()
            .into_entry(EntryKind::Transfer, Some(rate), p),
    )
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoanPaymentTx {
    pub meta: Meta,
    pub from_account: AccountId,
    pub loan_account: AccountId,
    pub principal: Money,
    pub interest: Money,
    pub fees: Money,
}

/// Cash leaves by the total; liability falls by principal only; interest and
/// fees are expenses.
pub fn record_loan_payment(conn: &mut Connection, r: &LoanPaymentTx) -> Result<EntryId> {
    let (from, loan) = (
        require_real(conn, r.from_account)?,
        require_real(conn, r.loan_account)?,
    );
    if loan.kind != AccountKind::Liability {
        return invalid("the loan account must be a liability");
    }
    let cur = r.principal.currency();
    if [r.interest.currency(), r.fees.currency()]
        .iter()
        .any(|c| *c != cur)
        || from.currency != Some(cur)
        || loan.currency != Some(cur)
    {
        return invalid("principal, interest, fees and both accounts must share one currency");
    }
    if [r.principal, r.interest, r.fees]
        .iter()
        .any(|m| m.minor() < 0)
    {
        return invalid("principal, interest and fees cannot be negative");
    }
    let total = r.principal.checked_add(r.interest)?.checked_add(r.fees)?;
    require_positive(total, "payment total")?;
    let st = r.meta.status;
    let mut p = vec![pos(r.from_account, total.checked_neg()?, "", st)];
    if !r.principal.is_zero() {
        p.push(pos(r.loan_account, r.principal, "principal", st));
    }
    let ex = system_account(conn, "interest_fees")?;
    if !r.interest.is_zero() {
        p.push(pos(ex, r.interest, "interest", Status::Pending));
    }
    if !r.fees.is_zero() {
        p.push(pos(ex, r.fees, "fees", Status::Pending));
    }
    post_entry(
        conn,
        &r.meta.clone().into_entry(EntryKind::LoanPayment, None, p),
    )
}

/// Explicit, visible correction of an account's balance against the
/// "Balance Adjustments" equity account. Used when no other explanation exists.
pub fn record_adjustment(
    conn: &mut Connection,
    meta: &Meta,
    account_id: AccountId,
    delta: Money,
) -> Result<EntryId> {
    require_real(conn, account_id)?;
    if delta.is_zero() {
        return invalid("adjustment cannot be zero");
    }
    let eq = system_account(conn, "adjustment")?;
    let st = meta.status;
    let p = vec![
        pos(account_id, delta, "", st),
        pos(eq, delta.checked_neg()?, "", Status::Pending),
    ];
    post_entry(
        conn,
        &meta.clone().into_entry(EntryKind::Adjustment, None, p),
    )
}
