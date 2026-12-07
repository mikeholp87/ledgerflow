//! Lowest-level write path. Everything that changes the ledger goes through
//! `post_entry_tx` / `replace_entry` / `void_entry`, which enforce:
//! balanced per currency, valid accounts/currencies, atomicity, revision
//! history, and protection of reconciled postings.

use crate::error::{invalid, LedgerError, Result};
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::Currency;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::BTreeMap;

struct AcctInfo {
    currency: Option<Currency>,
    archived: bool,
    name: String,
}

fn account_info(tx: &Connection, id: AccountId) -> Result<AcctInfo> {
    let row = tx
        .query_row(
            "SELECT kind, currency, is_archived, name FROM accounts WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let (kind, cur, arch, name) =
        row.ok_or_else(|| LedgerError::NotFound(format!("account #{id}")))?;
    let _ = kind;
    Ok(AcctInfo {
        currency: cur.map(|c| Currency::new(&c)).transpose()?,
        archived: arch != 0,
        name,
    })
}

/// Normalised payee key: trimmed, whitespace-collapsed, case-folded.
pub fn normalize_payee(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(crate) fn get_or_create_payee(tx: &Connection, name: &str) -> Result<i64> {
    let display = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if display.is_empty() || display.chars().count() > 200 {
        return invalid("payee name must be 1-200 characters");
    }
    let key = normalize_payee(&display);
    if let Some(id) = tx
        .query_row(
            "SELECT id, merged_into_id FROM payees WHERE normalized_name = ?1",
            [&key],
            |r| Ok(r.get::<_, Option<i64>>(1)?.unwrap_or(r.get::<_, i64>(0)?)),
        )
        .optional()?
    {
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO payees (uuid, name, normalized_name, created_at) VALUES (?1, ?2, ?3, ?4)",
        (new_uuid(), &display, &key, now_rfc3339()),
    )?;
    Ok(tx.last_insert_rowid())
}

fn get_or_create_tag(tx: &Connection, name: &str) -> Result<i64> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return invalid("tag must be 1-60 characters");
    }
    tx.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", [n])?;
    Ok(tx.query_row("SELECT id FROM tags WHERE name = ?1", [n], |r| r.get(0))?)
}

/// Validates a candidate entry against the live chart of accounts.
fn validate(tx: &Connection, e: &NewEntry) -> Result<(String, Option<String>)> {
    let date = check_date(&e.date)?;
    let posted = e.posted_date.as_deref().map(check_date).transpose()?;
    if e.postings.len() < 2 {
        return invalid("a transaction needs at least two postings");
    }
    if e.postings.len() > 200 {
        return invalid("too many postings (max 200)");
    }
    let mut sums: BTreeMap<Currency, i128> = BTreeMap::new();
    for p in &e.postings {
        if p.amount.is_zero() {
            return invalid("posting amount cannot be zero");
        }
        if p.status == Status::Reconciled {
            return invalid("new postings cannot be created as reconciled; use reconciliation");
        }
        let a = account_info(tx, p.account_id)?;
        if a.archived {
            return invalid(format!("account \"{}\" is archived", a.name));
        }
        if let Some(c) = a.currency {
            if c != p.amount.currency() {
                return invalid(format!(
                    "account \"{}\" holds {c}, but the amount is in {}",
                    a.name,
                    p.amount.currency()
                ));
            }
        }
        *sums.entry(p.amount.currency()).or_default() += i128::from(p.amount.minor());
    }
    for (cur, sum) in sums {
        if sum != 0 {
            return Err(LedgerError::Unbalanced {
                currency: cur.code().into(),
                diff_minor: i64::try_from(sum).unwrap_or(i64::MAX),
            });
        }
    }
    for t in &e.tags {
        if t.trim().is_empty() || t.chars().count() > 60 {
            return invalid("tag must be 1-60 characters");
        }
    }
    Ok((date, posted))
}

fn insert_children(tx: &Connection, entry_id: EntryId, e: &NewEntry) -> Result<()> {
    let mut ins = tx.prepare_cached(
        "INSERT INTO postings (entry_id, account_id, amount_minor, currency, memo, status, position)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (i, p) in e.postings.iter().enumerate() {
        ins.execute(params![
            entry_id,
            p.account_id,
            p.amount.minor(),
            p.amount.currency().code(),
            p.memo,
            p.status.as_str(),
            i64::try_from(i).unwrap_or(0)
        ])?;
    }
    for t in &e.tags {
        let tag_id = get_or_create_tag(tx, t)?;
        tx.execute(
            "INSERT OR IGNORE INTO transaction_tags (entry_id, tag_id) VALUES (?1, ?2)",
            (entry_id, tag_id),
        )?;
    }
    Ok(())
}

pub(crate) fn post_entry_tx(tx: &Transaction, e: &NewEntry) -> Result<EntryId> {
    let (date, posted) = validate(tx, e)?;
    let payee_id = e
        .payee
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .map(|p| get_or_create_payee(tx, p))
        .transpose()?;
    let now = now_rfc3339();
    tx.execute(
        "INSERT INTO journal_entries (uuid, entry_date, posted_date, kind, payee_id, memo, reference,
            exchange_rate, classification, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",
        params![
            new_uuid(),
            date,
            posted,
            e.kind.as_str(),
            payee_id,
            e.memo,
            e.reference,
            e.exchange_rate.map(|r| r.to_string()),
            e.classification.as_str(),
            now
        ],
    )?;
    let id = tx.last_insert_rowid();
    insert_children(tx, id, e)?;
    Ok(id)
}

/// Create a balanced entry atomically.
pub fn post_entry(conn: &mut Connection, e: &NewEntry) -> Result<EntryId> {
    let tx = conn.transaction()?;
    let id = post_entry_tx(&tx, e)?;
    tx.commit()?;
    Ok(id)
}

struct EntryState {
    revision: i64,
    kind: String,
    voided: bool,
}

fn entry_state(tx: &Connection, id: EntryId) -> Result<EntryState> {
    tx.query_row(
        "SELECT revision, kind, voided_by_entry_id IS NOT NULL FROM journal_entries WHERE id = ?1",
        [id],
        |r| {
            Ok(EntryState {
                revision: r.get(0)?,
                kind: r.get(1)?,
                voided: r.get(2)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("transaction #{id}")))
}

fn ensure_editable(tx: &Connection, id: EntryId, st: &EntryState, verb: &str) -> Result<()> {
    if st.voided {
        return Err(LedgerError::Protected(
            "this transaction has been voided and cannot be changed".into(),
        ));
    }
    if st.kind == "reversal" {
        return Err(LedgerError::Protected(
            "a reversal entry cannot be changed".into(),
        ));
    }
    let reconciled: i64 = tx.query_row(
        "SELECT count(*) FROM postings WHERE entry_id = ?1 AND status = 'reconciled'",
        [id],
        |r| r.get(0),
    )?;
    if reconciled > 0 {
        return Err(LedgerError::Protected(format!(
            "this transaction is part of a reconciled statement; {verb} would invalidate that reconciliation. \
             Reopen the reconciliation first."
        )));
    }
    Ok(())
}

/// JSON snapshot of an entry's complete current state.
fn snapshot(tx: &Connection, id: EntryId) -> Result<String> {
    let head: serde_json::Value = tx.query_row(
        "SELECT json_object('uuid', e.uuid, 'date', e.entry_date, 'posted_date', e.posted_date, 'kind', e.kind,
                'payee', p.name, 'memo', e.memo, 'reference', e.reference, 'exchange_rate', e.exchange_rate,
                'classification', e.classification, 'revision', e.revision)
         FROM journal_entries e LEFT JOIN payees p ON p.id = e.payee_id WHERE e.id = ?1",
        [id],
        |r| r.get::<_, String>(0),
    ).map(|s| serde_json::from_str(&s).unwrap_or_default())?;
    let mut stmt = tx.prepare(
        "SELECT account_id, amount_minor, currency, memo, status FROM postings WHERE entry_id = ?1 ORDER BY position, id",
    )?;
    let postings: Vec<serde_json::Value> = stmt
        .query_map([id], |r| {
            Ok(serde_json::json!({
                "account_id": r.get::<_, i64>(0)?, "amount_minor": r.get::<_, i64>(1)?.to_string(),
                "currency": r.get::<_, String>(2)?, "memo": r.get::<_, String>(3)?, "status": r.get::<_, String>(4)?,
            }))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut stmt = tx.prepare(
        "SELECT t.name FROM transaction_tags tt JOIN tags t ON t.id = tt.tag_id WHERE tt.entry_id = ?1 ORDER BY t.name",
    )?;
    let tags: Vec<String> = stmt
        .query_map([id], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(serde_json::json!({ "entry": head, "postings": postings, "tags": tags }).to_string())
}

pub(crate) fn save_revision(
    tx: &Connection,
    id: EntryId,
    revision: i64,
    reason: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO transaction_revisions (entry_id, revision, snapshot, reason, created_at) VALUES (?1,?2,?3,?4,?5)",
        (id, revision, snapshot(tx, id)?, reason, now_rfc3339()),
    )?;
    Ok(())
}

/// Replace an entry's contents. The previous state is preserved in
/// `transaction_revisions`. Refused for reconciled, voided or reversal entries.
/// Entries created and managed by another feature (an invoice, an invoice payment, an
/// investment trade or an asset valuation) must be changed through that feature, otherwise the
/// feature's own records (invoice balance, lots, valuations) would silently disagree with the
/// ledger. Returns a description of the owner, or `None` for an ordinary entry.
pub(crate) fn entry_owner(conn: &Connection, id: EntryId) -> Result<Option<String>> {
    let sql: [(&str, &str); 4] = [
        ("SELECT 'invoice ' || COALESCE(number, '') FROM invoices WHERE entry_id = ?1 LIMIT 1", "void the invoice from Invoices"),
        ("SELECT 'a payment on invoice ' || COALESCE(i.number, '') FROM invoice_payments p JOIN invoices i ON i.id = p.invoice_id WHERE p.entry_id = ?1 LIMIT 1", "void the payment from the invoice"),
        ("SELECT 'an investment trade' FROM investment_txns WHERE entry_id = ?1 LIMIT 1", "void the trade from Investments"),
        ("SELECT 'an asset valuation' FROM account_valuations WHERE entry_id = ?1 LIMIT 1", "void the valuation from Net Worth and Assets"),
    ];
    for (q, how) in sql {
        let owner: Option<String> = conn.query_row(q, [id], |r| r.get(0)).optional()?;
        if let Some(o) = owner {
            return Ok(Some(format!("{o}|{how}")));
        }
    }
    Ok(None)
}

fn ensure_not_owned(conn: &Connection, id: EntryId, verb: &str) -> Result<()> {
    if let Some(x) = entry_owner(conn, id)? {
        let (owner, how) = x.split_once('|').unwrap_or((&x, "use that feature"));
        return Err(LedgerError::Protected(format!(
            "this transaction belongs to {owner}, so it cannot be {verb} here; {how} instead"
        )));
    }
    Ok(())
}

pub fn replace_entry(conn: &mut Connection, id: EntryId, e: &NewEntry, reason: &str) -> Result<()> {
    ensure_not_owned(conn, id, "edited")?;
    let tx = conn.transaction()?;
    replace_entry_tx(&tx, id, e, reason)?;
    tx.commit()?;
    Ok(())
}

/// Same as [`replace_entry`], inside a caller-owned transaction (import commit).
pub(crate) fn replace_entry_tx(
    tx: &Transaction,
    id: EntryId,
    e: &NewEntry,
    reason: &str,
) -> Result<()> {
    let st = entry_state(tx, id)?;
    ensure_editable(tx, id, &st, "editing it")?;
    let (date, posted) = validate(tx, e)?;
    let payee_id = e
        .payee
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .map(|p| get_or_create_payee(tx, p))
        .transpose()?;
    save_revision(tx, id, st.revision, reason)?;
    tx.execute("DELETE FROM postings WHERE entry_id = ?1", [id])?;
    tx.execute("DELETE FROM transaction_tags WHERE entry_id = ?1", [id])?;
    tx.execute(
        "UPDATE journal_entries SET entry_date=?2, posted_date=?3, kind=?4, payee_id=?5, memo=?6, reference=?7,
            exchange_rate=?8, classification=?9, revision=revision+1, updated_at=?10 WHERE id=?1",
        params![
            id,
            date,
            posted,
            e.kind.as_str(),
            payee_id,
            e.memo,
            e.reference,
            e.exchange_rate.map(|r| r.to_string()),
            e.classification.as_str(),
            now_rfc3339()
        ],
    )?;
    insert_children(tx, id, e)?;
    Ok(())
}

/// Void by posting an exactly-opposite reversal entry (history is never deleted).
pub fn void_entry(conn: &mut Connection, id: EntryId, reason: &str) -> Result<EntryId> {
    ensure_not_owned(conn, id, "voided")?;
    let tx = conn.transaction()?;
    let rev = void_entry_tx(&tx, id, reason)?;
    tx.commit()?;
    Ok(rev)
}

/// Same as [`void_entry`], inside a caller-owned transaction (import rollback).
pub(crate) fn void_entry_tx(tx: &Transaction, id: EntryId, reason: &str) -> Result<EntryId> {
    let st = entry_state(tx, id)?;
    ensure_editable(tx, id, &st, "voiding it")?;
    let (date, payee_id): (String, Option<i64>) = tx.query_row(
        "SELECT entry_date, payee_id FROM journal_entries WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    save_revision(tx, id, st.revision, &format!("void: {reason}"))?;
    let now = now_rfc3339();
    tx.execute(
        // The reversal keeps the original's classification so business-only reports net out voids.
        "INSERT INTO journal_entries (uuid, entry_date, kind, payee_id, memo, reverses_entry_id, classification, created_at, updated_at)
         VALUES (?1, ?2, 'reversal', ?3, ?4, ?5, (SELECT classification FROM journal_entries WHERE id = ?5), ?6, ?6)",
        params![new_uuid(), date, payee_id, format!("Reversal of #{id}: {reason}"), id, now],
    )?;
    let rev_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO postings (entry_id, account_id, amount_minor, currency, memo, status, position)
         SELECT ?1, account_id, -amount_minor, currency, memo, 'pending', position FROM postings WHERE entry_id = ?2",
        (rev_id, id),
    )?;
    // A voided entry no longer represents its statement line: free it so the line can be imported again.
    tx.execute(
        // `AND active = 1` lets SQLite use the partial index; without it every void scans the whole table.
        "UPDATE import_links SET active = 0 WHERE entry_id = ?1 AND active = 1",
        [id],
    )?;
    tx.execute(
        "UPDATE journal_entries SET voided_by_entry_id = ?2, revision = revision + 1, updated_at = ?3 WHERE id = ?1",
        (id, rev_id, now),
    )?;
    Ok(rev_id)
}

/// Rebuild a `NewEntry` from a `transaction_revisions` snapshot (used to undo an
/// import's transfer conversion).
pub(crate) fn entry_from_snapshot(json: &str) -> Result<NewEntry> {
    let v: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| LedgerError::Validation(format!("corrupt snapshot: {e}")))?;
    let bad = || LedgerError::Validation("corrupt snapshot".into());
    let head = v.get("entry").ok_or_else(bad)?;
    let s = |k: &str| head.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let mut postings = vec![];
    for p in v
        .get("postings")
        .and_then(|p| p.as_array())
        .ok_or_else(bad)?
    {
        let minor: i64 = p
            .get("amount_minor")
            .and_then(|x| x.as_str())
            .and_then(|x| x.parse().ok())
            .ok_or_else(bad)?;
        let cur = Currency::new(p.get("currency").and_then(|x| x.as_str()).ok_or_else(bad)?)?;
        postings.push(NewPosting {
            account_id: p
                .get("account_id")
                .and_then(|x| x.as_i64())
                .ok_or_else(bad)?,
            amount: finance_core::Money::new(cur, minor),
            memo: p.get("memo").and_then(|x| x.as_str()).unwrap_or("").into(),
            status: Status::parse(
                p.get("status")
                    .and_then(|x| x.as_str())
                    .unwrap_or("pending"),
            )?,
        });
    }
    Ok(NewEntry {
        date: s("date").ok_or_else(bad)?,
        posted_date: s("posted_date"),
        kind: EntryKind::parse(&s("kind").ok_or_else(bad)?)?,
        payee: s("payee"),
        memo: s("memo").unwrap_or_default(),
        reference: s("reference").unwrap_or_default(),
        exchange_rate: s("exchange_rate").and_then(|r| r.parse().ok()),
        classification: if s("classification").as_deref() == Some("business") {
            Classification::Business
        } else {
            Classification::Personal
        },
        tags: v
            .get("tags")
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        postings,
    })
}

/// Public so imports can record the pre-conversion state of an entry.
pub(crate) fn snapshot_of(tx: &Connection, id: EntryId) -> Result<String> {
    snapshot(tx, id)
}

/// Mark a posting's status (pending/cleared). Reconciled is set only by reconciliation.
pub fn set_posting_status(conn: &Connection, posting_id: i64, status: Status) -> Result<()> {
    if status == Status::Reconciled {
        return invalid("use reconciliation to mark postings reconciled");
    }
    let cur: String = conn
        .query_row(
            "SELECT status FROM postings WHERE id = ?1",
            [posting_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("posting #{posting_id}")))?;
    if cur == "reconciled" {
        return Err(LedgerError::Protected(
            "reconciled postings cannot change status".into(),
        ));
    }
    conn.execute(
        "UPDATE postings SET status = ?2 WHERE id = ?1",
        (posting_id, status.as_str()),
    )?;
    Ok(())
}

/// Ledger-wide self check: every entry balances in every currency.
/// Returns descriptions of violations (empty = healthy).
pub fn verify_balanced(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT entry_id, currency, SUM(amount_minor) FROM postings GROUP BY entry_id, currency HAVING SUM(amount_minor) <> 0",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(format!(
                "entry #{} unbalanced in {} by {}",
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PostingDetail {
    pub id: i64,
    pub account_id: AccountId,
    pub account_name: String,
    pub amount: finance_core::Money,
    pub memo: String,
    pub status: Status,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct EntryDetail {
    pub id: EntryId,
    pub date: String,
    pub posted_date: Option<String>,
    pub kind: EntryKind,
    pub payee: Option<String>,
    pub memo: String,
    pub reference: String,
    pub exchange_rate: Option<String>,
    pub classification: String,
    pub tags: Vec<String>,
    pub revision: i64,
    pub voided: bool,
    pub reverses_entry_id: Option<EntryId>,
    pub postings: Vec<PostingDetail>,
}

#[allow(clippy::type_complexity)]
pub fn get_entry(conn: &Connection, id: EntryId) -> Result<EntryDetail> {
    let head = conn
        .query_row(
            "SELECT e.entry_date, e.posted_date, e.kind, py.name, e.memo, e.reference, e.exchange_rate, e.classification,
                    e.revision, e.voided_by_entry_id IS NOT NULL, e.reverses_entry_id
             FROM journal_entries e LEFT JOIN payees py ON py.id = e.payee_id WHERE e.id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?, r.get::<_, String>(7)?, r.get::<_, i64>(8)?,
                    r.get::<_, bool>(9)?, r.get::<_, Option<i64>>(10)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("transaction #{id}")))?;
    let mut stmt = conn.prepare(
        "SELECT p.id, p.account_id, a.name, p.amount_minor, p.currency, p.memo, p.status
         FROM postings p JOIN accounts a ON a.id = p.account_id WHERE p.entry_id = ?1 ORDER BY p.position, p.id",
    )?;
    let raw: Vec<(i64, i64, String, i64, String, String, String)> = stmt
        .query_map([id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let postings = raw
        .into_iter()
        .map(|(pid, account_id, account_name, amt, cur, memo, st)| {
            Ok(PostingDetail {
                id: pid,
                account_id,
                account_name,
                amount: finance_core::Money::new(Currency::new(&cur)?, amt),
                memo,
                status: Status::parse(&st)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut stmt = conn.prepare(
        "SELECT t.name FROM transaction_tags tt JOIN tags t ON t.id = tt.tag_id WHERE tt.entry_id = ?1 ORDER BY t.name",
    )?;
    let tags: Vec<String> = stmt
        .query_map([id], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(EntryDetail {
        id,
        date: head.0,
        posted_date: head.1,
        kind: EntryKind::parse(&head.2)?,
        payee: head.3,
        memo: head.4,
        reference: head.5,
        exchange_rate: head.6,
        classification: head.7,
        tags,
        revision: head.8,
        voided: head.9,
        reverses_entry_id: head.10,
        postings,
    })
}
