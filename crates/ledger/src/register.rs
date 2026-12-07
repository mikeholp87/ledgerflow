//! Paged, searchable account register with running balances.

use crate::accounts::get_account;
use crate::error::{invalid, Result};
use crate::types::*;
use finance_core::{Currency, Money};
use rusqlite::{types::Value, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cursor {
    pub date: String,
    pub entry_id: i64,
    pub posting_id: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegisterQuery {
    pub account_id: AccountId,
    pub search: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub status: Option<Status>,
    pub category_id: Option<AccountId>,
    #[serde(default)]
    pub newest_first: bool,
    pub limit: Option<u32>,
    pub after: Option<Cursor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterRow {
    pub entry_id: EntryId,
    pub posting_id: i64,
    pub date: String,
    pub kind: EntryKind,
    pub payee: Option<String>,
    pub memo: String,
    pub reference: String,
    /// Effect on this account (signed ledger amount).
    pub amount: Money,
    pub running_balance: Money,
    pub status: Status,
    /// Other side of the transaction, e.g. category, other account or "Split (3)".
    pub counter: String,
    pub tags: Vec<String>,
    pub voided: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterPage {
    pub rows: Vec<RegisterRow>,
    pub next: Option<Cursor>,
}

fn like_escape(s: &str) -> String {
    format!(
        "%{}%",
        s.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

type RawRow = (
    i64,
    i64,
    String,
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
    bool,
);

pub fn register(conn: &Connection, q: &RegisterQuery) -> Result<RegisterPage> {
    let acct = get_account(conn, q.account_id)?;
    let Some(cur) = acct.currency else {
        return invalid("account has no currency");
    };
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let mut conds: Vec<String> = vec![];
    let mut args: Vec<Value> = vec![Value::Integer(q.account_id)];
    let push = |cond: &str, v: Value, conds: &mut Vec<String>, args: &mut Vec<Value>| {
        args.push(v);
        conds.push(cond.replace('?', &format!("?{}", args.len())));
    };
    if let Some(f) = &q.from {
        push("d >= ?", Value::Text(check_date(f)?), &mut conds, &mut args);
    }
    if let Some(t) = &q.to {
        push("d <= ?", Value::Text(check_date(t)?), &mut conds, &mut args);
    }
    if let Some(s) = q.status {
        push(
            "status = ?",
            Value::Text(s.as_str().into()),
            &mut conds,
            &mut args,
        );
    }
    if let Some(c) = q.category_id {
        push(
            "EXISTS (SELECT 1 FROM postings x WHERE x.entry_id = eid AND x.account_id = ?)",
            Value::Integer(c),
            &mut conds,
            &mut args,
        );
    }
    if let Some(s) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push(Value::Text(like_escape(s)));
        let n = args.len();
        conds.push(format!(
            "(COALESCE(payee,'') LIKE ?{n} ESCAPE '\\' OR memo LIKE ?{n} ESCAPE '\\' OR reference LIKE ?{n} ESCAPE '\\'
              OR EXISTS (SELECT 1 FROM postings x JOIN accounts xa ON xa.id = x.account_id
                         WHERE x.entry_id = eid AND x.account_id <> ?1 AND xa.name LIKE ?{n} ESCAPE '\\')
              OR EXISTS (SELECT 1 FROM transaction_tags tt JOIN tags t ON t.id = tt.tag_id
                         WHERE tt.entry_id = eid AND t.name LIKE ?{n} ESCAPE '\\'))"
        ));
    }
    if let Some(c) = &q.after {
        args.push(Value::Text(check_date(&c.date)?));
        let (a, b, e) = (args.len(), args.len() + 1, args.len() + 2);
        args.push(Value::Integer(c.entry_id));
        args.push(Value::Integer(c.posting_id));
        let op = if q.newest_first { "<" } else { ">" };
        conds.push(format!("(d, eid, pid) {op} (?{a}, ?{b}, ?{e})"));
    }
    let where_sql = if conds.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conds.join(" AND "))
    };
    let order = if q.newest_first { "DESC" } else { "ASC" };
    args.push(Value::Integer(i64::from(limit) + 1));
    let limit_idx = args.len();
    let sql = format!(
        "WITH base AS (
            SELECT p.id AS pid, p.entry_id AS eid, p.entry_date AS d, p.amount_minor AS amt, p.status AS status,
                   e.kind AS kind, e.memo AS memo, e.reference AS reference, e.payee_id AS payee_id,
                   e.voided_by_entry_id IS NOT NULL AS voided
            FROM postings p JOIN journal_entries e ON e.id = p.entry_id
            WHERE p.account_id = ?1)
         SELECT pid, eid, d, amt, status, kind, memo, reference, py.name AS payee, voided
         FROM base LEFT JOIN payees py ON py.id = base.payee_id
         {where_sql}
         ORDER BY d {order}, eid {order}, pid {order}
         LIMIT ?{limit_idx}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let raw: Vec<RawRow> = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let has_more = raw.len() > limit as usize;
    let mut page: Vec<RawRow> = raw.into_iter().take(limit as usize).collect();
    // Running balances are always computed over the *whole* account (filters
    // never change them): one indexed range sum for the first row, then the
    // sums of the gaps between consecutive rows.
    if q.newest_first {
        page.reverse();
    }
    let mut running: Vec<i64> = Vec::with_capacity(page.len());
    let range_sum = |lo: Option<(&str, i64, i64)>, hi: (&str, i64, i64)| -> Result<i64> {
        let v: i64 = match lo {
            None => conn.query_row(
                "SELECT COALESCE(SUM(amount_minor), 0) FROM postings
                 WHERE account_id = ?1 AND (entry_date, entry_id, id) <= (?2, ?3, ?4)",
                rusqlite::params![q.account_id, hi.0, hi.1, hi.2],
                |r| r.get(0),
            )?,
            Some(lo) => conn.query_row(
                "SELECT COALESCE(SUM(amount_minor), 0) FROM postings
                 WHERE account_id = ?1 AND (entry_date, entry_id, id) > (?2, ?3, ?4)
                   AND (entry_date, entry_id, id) <= (?5, ?6, ?7)",
                rusqlite::params![q.account_id, lo.0, lo.1, lo.2, hi.0, hi.1, hi.2],
                |r| r.get(0),
            )?,
        };
        Ok(v)
    };
    let mut prev: Option<(&str, i64, i64)> = None;
    let mut acc = 0i64;
    for r in &page {
        let key = (r.2.as_str(), r.1, r.0);
        acc += range_sum(prev, key)?;
        running.push(acc);
        prev = Some(key);
    }
    if q.newest_first {
        page.reverse();
        running.reverse();
    }
    let mut rows = Vec::with_capacity(page.len());
    for ((pid, eid, d, amt, status, kind, memo, reference, payee, voided), run) in
        page.into_iter().zip(running)
    {
        let kind = EntryKind::parse(&kind)?;
        rows.push(RegisterRow {
            entry_id: eid,
            posting_id: pid,
            counter: counter_label(conn, eid, q.account_id, kind)?,
            tags: entry_tags(conn, eid)?,
            date: d,
            kind,
            payee,
            memo,
            reference,
            amount: Money::new(cur, amt),
            running_balance: Money::new(cur, run),
            status: Status::parse(&status)?,
            voided,
        });
    }
    let next = if has_more {
        rows.last().map(|r| Cursor {
            date: r.date.clone(),
            entry_id: r.entry_id,
            posting_id: r.posting_id,
        })
    } else {
        None
    };
    Ok(RegisterPage { rows, next })
}

fn entry_tags(conn: &Connection, entry_id: EntryId) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.name FROM transaction_tags tt JOIN tags t ON t.id = tt.tag_id WHERE tt.entry_id = ?1 ORDER BY t.name",
    )?;
    let v = stmt
        .query_map([entry_id], |r| r.get(0))?
        .collect::<std::result::Result<Vec<String>, _>>()?;
    Ok(v)
}

fn counter_label(
    conn: &Connection,
    entry_id: EntryId,
    account_id: AccountId,
    kind: EntryKind,
) -> Result<String> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.name, a.kind, a.subtype FROM postings p JOIN accounts a ON a.id = p.account_id
         WHERE p.entry_id = ?1 AND p.account_id <> ?2 ORDER BY p.position, p.id",
    )?;
    let others: Vec<(String, String, String)> = stmt
        .query_map((entry_id, account_id), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let label = match kind {
        EntryKind::Transfer | EntryKind::LoanPayment => {
            let mut names: Vec<&str> = others
                .iter()
                .filter(|(_, k, _)| k == "asset" || k == "liability")
                .map(|(n, _, _)| n.as_str())
                .collect();
            names.dedup();
            if names.is_empty() {
                "Transfer".to_string()
            } else {
                names.join(", ")
            }
        }
        _ => {
            let mut distinct: Vec<&str> = others.iter().map(|(n, _, _)| n.as_str()).collect();
            distinct.sort_unstable();
            distinct.dedup();
            match distinct.as_slice() {
                [] => String::new(),
                [one] => (*one).to_string(),
                many => format!("Split ({})", many.len()),
            }
        }
    };
    Ok(label)
}

#[derive(Debug, Clone, Serialize)]
pub struct EntrySummary {
    pub entry_id: EntryId,
    pub date: String,
    pub kind: EntryKind,
    pub payee: Option<String>,
    pub memo: String,
    pub account_name: String,
    pub amount: Money,
}

/// Latest entries across all accounts (for the dashboard). Amount is the
/// first real-account posting of the entry.
#[allow(clippy::type_complexity)] // raw SQL row tuple, converted immediately
pub fn recent_entries(conn: &Connection, limit: u32) -> Result<Vec<EntrySummary>> {
    let mut stmt = conn.prepare(
        "SELECT e.id, e.entry_date, e.kind, py.name, e.memo, a.name, p.amount_minor, p.currency
         FROM journal_entries e
         JOIN postings p ON p.id = (SELECT p2.id FROM postings p2 JOIN accounts a2 ON a2.id = p2.account_id
                                    WHERE p2.entry_id = e.id AND a2.kind IN ('asset','liability')
                                    ORDER BY p2.position, p2.id LIMIT 1)
         JOIN accounts a ON a.id = p.account_id
         LEFT JOIN payees py ON py.id = e.payee_id
         WHERE e.kind <> 'opening'
         ORDER BY e.entry_date DESC, e.id DESC LIMIT ?1",
    )?;
    let rows: Vec<(
        i64,
        String,
        String,
        Option<String>,
        String,
        String,
        i64,
        String,
    )> = stmt
        .query_map([limit.clamp(1, 200)], |r| {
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
    rows.into_iter()
        .map(|(id, date, kind, payee, memo, account_name, amt, cur)| {
            Ok(EntrySummary {
                entry_id: id,
                date,
                kind: EntryKind::parse(&kind)?,
                payee,
                memo,
                account_name,
                amount: Money::new(Currency::new(&cur)?, amt),
            })
        })
        .collect()
}
