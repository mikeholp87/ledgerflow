//! Bank reconciliation.
//!
//! Workflow: start (statement date + opening/closing balances) → select the postings that appear on
//! the statement → difference must be exactly zero → complete (selected postings become `reconciled`
//! and are protected from edits). A non-zero difference can only be closed by a *visible, documented
//! adjustment entry*; the app never creates hidden balancing entries.
//!
//! Sign handling: statement balances are entered as the user sees them (a credit-card balance is the
//! amount owed). Internally the ledger sign is used; liabilities are flipped for display.

use crate::accounts::{get_account, system_account};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::post_entry_tx;
use crate::types::*;
use database::now_rfc3339;
use finance_core::{Currency, Money};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize)]
pub struct Reconciliation {
    pub id: i64,
    pub account_id: AccountId,
    pub account_name: String,
    pub liability: bool,
    pub statement_date: String,
    /// as the user sees it (liabilities: amount owed)
    pub opening: Money,
    pub closing: Money,
    pub status: String,
    pub adjustment_entry_id: Option<EntryId>,
    pub note: String,
    pub created_at: String,
    pub completed_at: Option<String>,
    pub reopened_at: Option<String>,
    pub reopen_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub posting_id: i64,
    pub entry_id: EntryId,
    pub date: String,
    pub payee: Option<String>,
    pub memo: String,
    /// effect on the account's displayed balance (liabilities flipped)
    pub amount: Money,
    pub status: Status,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub statement_closing: Money,
    pub calculated_balance: Money,
    /// closing − calculated; must be zero to complete without an adjustment
    pub difference: Money,
    pub reconciled_balance: Money,
    pub opening_matches: bool,
    pub outstanding_deposits: Money,
    pub outstanding_payments: Money,
    pub selected_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub reconciliation: Reconciliation,
    pub candidates: Vec<Candidate>,
    pub summary: Summary,
}

fn flip(liability: bool, v: i64) -> i64 {
    if liability {
        -v
    } else {
        v
    }
}

const COLS: &str = "r.id, r.account_id, a.name, a.kind, a.currency, r.statement_date, r.opening_minor, r.closing_minor, r.status, r.adjustment_entry_id, r.note, r.created_at, r.completed_at, r.reopened_at, r.reopen_reason";

fn row_to_rec(r: &rusqlite::Row) -> rusqlite::Result<Reconciliation> {
    let cur: String = r.get(4)?;
    let c = Currency::new(&cur).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            e.to_string().into(),
        )
    })?;
    let liability = r.get::<_, String>(3)? == "liability";
    Ok(Reconciliation {
        id: r.get(0)?,
        account_id: r.get(1)?,
        account_name: r.get(2)?,
        liability,
        statement_date: r.get(5)?,
        opening: Money::new(c, flip(liability, r.get(6)?)),
        closing: Money::new(c, flip(liability, r.get(7)?)),
        status: r.get(8)?,
        adjustment_entry_id: r.get(9)?,
        note: r.get(10)?,
        created_at: r.get(11)?,
        completed_at: r.get(12)?,
        reopened_at: r.get(13)?,
        reopen_reason: r.get(14)?,
    })
}

fn load(conn: &Connection, id: i64) -> Result<Reconciliation> {
    conn.query_row(&format!("SELECT {COLS} FROM reconciliations r JOIN accounts a ON a.id = r.account_id WHERE r.id = ?1"), [id], row_to_rec)
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("reconciliation #{id}")))
}

pub fn start(
    conn: &Connection,
    account_id: AccountId,
    statement_date: &str,
    opening: Money,
    closing: Money,
) -> Result<i64> {
    let acct = get_account(conn, account_id)?;
    if !acct.kind.is_real() {
        return invalid("only asset and liability accounts can be reconciled");
    }
    if acct.currency != Some(opening.currency()) || opening.currency() != closing.currency() {
        return invalid("statement balances must be in the account currency");
    }
    let date = check_date(statement_date)?;
    let open: i64 = conn.query_row(
        "SELECT count(*) FROM reconciliations WHERE account_id=?1 AND status='in_progress'",
        [account_id],
        |r| r.get(0),
    )?;
    if open > 0 {
        return invalid(
            "this account already has a reconciliation in progress; finish or cancel it first",
        );
    }
    let last: Option<String> = conn.query_row("SELECT MAX(statement_date) FROM reconciliations WHERE account_id=?1 AND status='completed'", [account_id], |r| r.get(0))?;
    if last.as_deref().is_some_and(|l| date.as_str() <= l) {
        return invalid(format!(
            "the statement date must be after the last reconciled statement ({})",
            last.unwrap_or_default()
        ));
    }
    let liab = acct.kind == AccountKind::Liability;
    conn.execute(
        "INSERT INTO reconciliations (account_id, statement_date, opening_minor, closing_minor, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![account_id, date, flip(liab, opening.minor()), flip(liab, closing.minor()), now_rfc3339()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn view(conn: &Connection, id: i64) -> Result<View> {
    let rec = load(conn, id)?;
    let liab = rec.liability;
    let cur = rec.closing.currency();
    let reconciled: i64 = conn.query_row("SELECT COALESCE(SUM(amount_minor),0) FROM postings WHERE account_id=?1 AND status='reconciled'", [rec.account_id], |r| r.get(0))?;
    let mut stmt = conn.prepare(
        "SELECT p.id, p.entry_id, p.entry_date, py.name, e.memo, p.amount_minor, p.status, ri.posting_id IS NOT NULL
         FROM postings p JOIN journal_entries e ON e.id = p.entry_id LEFT JOIN payees py ON py.id = e.payee_id
         LEFT JOIN reconciliation_items ri ON ri.posting_id = p.id AND ri.reconciliation_id = ?3
         WHERE p.account_id = ?1 AND p.entry_date <= ?2 AND (p.status IN ('pending','cleared') OR ri.posting_id IS NOT NULL)
         ORDER BY p.entry_date, p.entry_id, p.id",
    )?;
    #[allow(clippy::type_complexity)]
    let raw: Vec<(i64, i64, String, Option<String>, String, i64, String, bool)> = stmt
        .query_map(params![rec.account_id, rec.statement_date, id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let candidates: Vec<Candidate> = raw
        .into_iter()
        .map(|(pid, eid, date, payee, memo, amt, st, sel)| {
            Ok(Candidate {
                posting_id: pid,
                entry_id: eid,
                date,
                payee,
                memo,
                amount: Money::new(cur, flip(liab, amt)),
                status: Status::parse(&st)?,
                selected: sel,
            })
        })
        .collect::<Result<_>>()?;
    let sel_sum: i64 = candidates
        .iter()
        .filter(|c| c.selected)
        .map(|c| c.amount.minor())
        .sum();
    // all values below are in "displayed" sign (liabilities flipped)
    let reconciled_disp = flip(liab, reconciled);
    let calculated = reconciled_disp + sel_sum;
    let (mut dep, mut pay) = (0i64, 0i64);
    for c in candidates.iter().filter(|c| !c.selected) {
        if c.amount.minor() > 0 {
            dep += c.amount.minor();
        } else {
            pay += c.amount.minor();
        }
    }
    let summary = Summary {
        statement_closing: rec.closing,
        calculated_balance: Money::new(cur, calculated),
        difference: Money::new(cur, rec.closing.minor() - calculated),
        reconciled_balance: Money::new(cur, reconciled_disp),
        opening_matches: rec.opening.minor() == reconciled_disp,
        outstanding_deposits: Money::new(cur, dep),
        outstanding_payments: Money::new(cur, pay),
        selected_count: candidates.iter().filter(|c| c.selected).count(),
    };
    Ok(View {
        reconciliation: rec,
        candidates,
        summary,
    })
}

fn require_in_progress(conn: &Connection, id: i64) -> Result<Reconciliation> {
    let r = load(conn, id)?;
    if r.status != "in_progress" {
        return invalid("this reconciliation is not in progress");
    }
    Ok(r)
}

/// Add or remove postings from the statement selection.
pub fn set_selected(
    conn: &mut Connection,
    id: i64,
    posting_ids: &[i64],
    selected: bool,
) -> Result<()> {
    let rec = require_in_progress(conn, id)?;
    let tx = conn.transaction()?;
    for pid in posting_ids {
        if selected {
            let ok: i64 = tx.query_row(
                "SELECT count(*) FROM postings WHERE id=?1 AND account_id=?2 AND entry_date <= ?3 AND status IN ('pending','cleared')",
                params![pid, rec.account_id, rec.statement_date],
                |r| r.get(0),
            )?;
            if ok == 0 {
                return invalid("that transaction is not available for this statement (wrong account, after the statement date, or already reconciled)");
            }
            tx.execute("INSERT OR IGNORE INTO reconciliation_items (reconciliation_id, posting_id) VALUES (?1,?2)", (id, pid))?;
        } else {
            tx.execute(
                "DELETE FROM reconciliation_items WHERE reconciliation_id=?1 AND posting_id=?2",
                (id, pid),
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn cancel(conn: &mut Connection, id: i64) -> Result<()> {
    require_in_progress(conn, id)?;
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM reconciliation_items WHERE reconciliation_id=?1",
        [id],
    )?;
    tx.execute("DELETE FROM reconciliations WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(())
}

/// Complete the reconciliation. The difference must be zero, unless `adjustment_note` documents a
/// visible adjustment entry (dated the statement date) that makes it zero.
pub fn complete(conn: &mut Connection, id: i64, adjustment_note: Option<&str>) -> Result<()> {
    let rec = require_in_progress(conn, id)?;
    let v = view(conn, id)?;
    let diff_disp = v.summary.difference.minor();
    let tx = conn.transaction()?;
    let mut items: Vec<i64> = {
        let mut stmt =
            tx.prepare("SELECT posting_id FROM reconciliation_items WHERE reconciliation_id=?1")?;
        let ids = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        ids
    };
    let mut adj_entry = None;
    if diff_disp != 0 {
        let note = adjustment_note.map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| {
            LedgerError::Validation(format!(
                "the statement and your records differ by {}; find the missing or wrong transactions, or complete with a documented adjustment",
                v.summary.difference
            ))
        })?;
        let delta = flip(rec.liability, diff_disp); // back to ledger sign
        let cur = rec.closing.currency();
        let eq = system_account(&tx, "adjustment")?;
        let entry = NewEntry {
            date: rec.statement_date.clone(),
            posted_date: None,
            kind: EntryKind::Adjustment,
            payee: None,
            memo: format!("Reconciliation adjustment: {note}"),
            reference: format!("reconciliation:{id}"),
            exchange_rate: None,
            classification: Classification::Personal,
            tags: vec![],
            postings: vec![
                NewPosting {
                    account_id: rec.account_id,
                    amount: Money::new(cur, delta),
                    memo: String::new(),
                    status: Status::Cleared,
                },
                NewPosting {
                    account_id: eq,
                    amount: Money::new(cur, -delta),
                    memo: String::new(),
                    status: Status::Pending,
                },
            ],
        };
        let eid = post_entry_tx(&tx, &entry)?;
        let pid: i64 = tx.query_row(
            "SELECT id FROM postings WHERE entry_id=?1 AND account_id=?2",
            (eid, rec.account_id),
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO reconciliation_items (reconciliation_id, posting_id) VALUES (?1,?2)",
            (id, pid),
        )?;
        items.push(pid);
        adj_entry = Some(eid);
    }
    // every item must still be valid and unreconciled
    let valid: BTreeSet<i64> = {
        let mut stmt = tx.prepare("SELECT p.id FROM postings p JOIN reconciliation_items ri ON ri.posting_id = p.id WHERE ri.reconciliation_id=?1 AND p.account_id=?2 AND p.entry_date <= ?3 AND p.status IN ('pending','cleared')")?;
        let ids = stmt
            .query_map(params![id, rec.account_id, rec.statement_date], |r| {
                r.get(0)
            })?
            .collect::<std::result::Result<_, _>>()?;
        ids
    };
    if items.iter().any(|i| !valid.contains(i)) {
        return invalid("some selected transactions changed since they were selected; reopen the list and review them");
    }
    tx.execute(
        "UPDATE postings SET status='reconciled' WHERE id IN (SELECT posting_id FROM reconciliation_items WHERE reconciliation_id=?1)",
        [id],
    )?;
    // post-condition: the reconciled balance now equals the statement closing balance
    let ledger_reconciled: i64 = tx.query_row("SELECT COALESCE(SUM(amount_minor),0) FROM postings WHERE account_id=?1 AND status='reconciled'", [rec.account_id], |r| r.get(0))?;
    if flip(rec.liability, ledger_reconciled) != rec.closing.minor() {
        return Err(LedgerError::Protected("internal check failed: reconciled balance does not equal the statement balance; nothing was changed".into()));
    }
    tx.execute(
        "UPDATE reconciliations SET status='completed', completed_at=?2, adjustment_entry_id=?3, note=?4 WHERE id=?1",
        params![id, now_rfc3339(), adj_entry, adjustment_note.unwrap_or("")],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'reconciliation_completed', ?2)",
        (
            now_rfc3339(),
            format!(
                "account {} statement {} items {}{}",
                rec.account_id,
                rec.statement_date,
                items.len(),
                if adj_entry.is_some() {
                    " with adjustment"
                } else {
                    ""
                }
            ),
        ),
    )?;
    tx.commit()?;
    Ok(())
}

/// Reopen the most recent completed reconciliation of an account. Its postings go back to
/// `cleared`; any adjustment entry stays as an ordinary entry. Always audited with a reason.
pub fn reopen(conn: &mut Connection, id: i64, reason: &str) -> Result<()> {
    let rec = load(conn, id)?;
    if rec.status != "completed" {
        return invalid("only a completed reconciliation can be reopened");
    }
    if reason.trim().is_empty() {
        return invalid("give a reason for reopening; it is recorded in the audit log");
    }
    let latest: i64 = conn.query_row(
        "SELECT MAX(id) FROM reconciliations WHERE account_id=?1 AND status='completed'",
        [rec.account_id],
        |r| r.get(0),
    )?;
    if latest != id {
        return invalid("reopen the most recent reconciliation of this account first");
    }
    let tx = conn.transaction()?;
    let n = tx.execute(
        "UPDATE postings SET status='cleared' WHERE status='reconciled' AND id IN (SELECT posting_id FROM reconciliation_items WHERE reconciliation_id=?1)",
        [id],
    )?;
    tx.execute("UPDATE reconciliations SET status='reopened', reopened_at=?2, reopen_reason=?3 WHERE id=?1", params![id, now_rfc3339(), reason.trim()])?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'reconciliation_reopened', ?2)",
        (
            now_rfc3339(),
            format!(
                "account {} statement {} postings {} reason: {}",
                rec.account_id,
                rec.statement_date,
                n,
                reason.trim()
            ),
        ),
    )?;
    tx.commit()?;
    Ok(())
}

pub fn history(conn: &Connection, account_id: AccountId) -> Result<Vec<Reconciliation>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM reconciliations r JOIN accounts a ON a.id = r.account_id WHERE r.account_id=?1 ORDER BY r.statement_date DESC, r.id DESC"))?;
    let rows = stmt
        .query_map([account_id], row_to_rec)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The in-progress session of an account, if any.
pub fn open_session(conn: &Connection, account_id: AccountId) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM reconciliations WHERE account_id=?1 AND status='in_progress'",
            [account_id],
            |r| r.get(0),
        )
        .optional()?)
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountReconStatus {
    pub account_id: AccountId,
    pub account_name: String,
    pub last_statement_date: Option<String>,
    pub unreconciled_count: i64,
    /// true when there is activity but no reconciliation within `stale_days`
    pub needs_attention: bool,
}

pub fn status_by_account(
    conn: &Connection,
    today: &str,
    stale_days: i64,
) -> Result<Vec<AccountReconStatus>> {
    let today = check_date(today)?;
    let cutoff = crate::dateutil::fmt(crate::dateutil::add_days(
        crate::types::parse_date(&today)?,
        -stale_days,
    )?);
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name,
                (SELECT MAX(statement_date) FROM reconciliations r WHERE r.account_id = a.id AND r.status='completed'),
                (SELECT count(*) FROM postings p WHERE p.account_id = a.id AND p.status <> 'reconciled'),
                (SELECT MIN(p.entry_date) FROM postings p WHERE p.account_id = a.id AND p.status <> 'reconciled' AND p.entry_date <= ?1)
         FROM accounts a WHERE a.kind IN ('asset','liability') AND a.is_archived = 0 ORDER BY a.name",
    )?;
    let rows = stmt
        .query_map([&cutoff], |r| {
            let last: Option<String> = r.get(2)?;
            let count: i64 = r.get(3)?;
            let old_unrec: Option<String> = r.get(4)?;
            Ok(AccountReconStatus {
                account_id: r.get(0)?,
                account_name: r.get(1)?,
                last_statement_date: last,
                unreconciled_count: count,
                needs_attention: count > 0 && old_unrec.is_some(),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}
