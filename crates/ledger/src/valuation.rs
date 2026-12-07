//! Asset valuations and net-worth history.
//!
//! A valuation states what an asset (house, car, brokerage account...) is worth on a
//! date. If that differs from the ledger balance on that date, an ordinary
//! `adjustment` entry for exactly the difference is posted against the system
//! equity account "Valuation Adjustments", so every figure (net worth, history,
//! reports) stays derived from postings. Valuation changes are not income or
//! expense. Valuations must be entered in date order and only the latest can be
//! voided, because each one is measured against the balance that includes the earlier ones.

use crate::accounts::get_account;
use crate::balances::account_balances;
use crate::dateutil::{month_range, ym_add, ym_range};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::{post_entry_tx, void_entry_tx};
use crate::rates;
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Money, RoundingPolicy};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

const POLICY: RoundingPolicy = RoundingPolicy::HalfEven;

/// Subtype of the equity account that absorbs valuation changes.
pub const VALUATION_SUBTYPE: &str = "valuation";

/// The system equity account for valuation changes, created on first use
/// (vaults created before schema v5 do not have it yet).
pub fn valuation_account(conn: &Connection) -> Result<AccountId> {
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM accounts WHERE is_system = 1 AND subtype = ?1",
            [VALUATION_SUBTYPE],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO accounts (uuid, kind, subtype, name, is_system, created_at) VALUES (?1,'equity',?2,'Valuation Adjustments',1,?3)",
        params![new_uuid(), VALUATION_SUBTYPE, now_rfc3339()],
    )?;
    Ok(conn.last_insert_rowid())
}

fn valuable(conn: &Connection, id: AccountId) -> Result<Account> {
    let a = get_account(conn, id)?;
    if a.kind != AccountKind::Asset
        || CASH_SUBTYPES.contains(&a.subtype.as_str())
        || a.subtype == "receivable"
    {
        return invalid("valuations are for property, investment and other non-cash assets; reconcile cash accounts against statements instead");
    }
    if a.is_archived {
        return invalid("this account is archived");
    }
    Ok(a)
}

#[derive(Debug, Clone, Serialize)]
pub struct Valuation {
    pub id: i64,
    pub account_id: AccountId,
    pub date: String,
    pub value: Money,
    /// Change posted to the ledger by this valuation (zero if the value already matched).
    pub delta: Money,
    pub note: String,
    pub entry_id: Option<EntryId>,
    pub voided: bool,
}

pub(crate) fn balance_on(conn: &Connection, account: AccountId, date: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM postings WHERE account_id = ?1 AND entry_date <= ?2",
        params![account, date],
        |r| r.get(0),
    )?)
}

/// Record what an asset is worth on `date`.
pub fn record(
    conn: &mut Connection,
    account_id: AccountId,
    date: &str,
    value: Money,
    note: &str,
) -> Result<Valuation> {
    let a = valuable(conn, account_id)?;
    let cur = a
        .currency
        .ok_or_else(|| LedgerError::Validation("account has no currency".into()))?;
    if value.currency() != cur {
        return invalid(format!("the value must be in {cur}, the account currency"));
    }
    if value.minor() < 0 {
        return invalid("an asset's value cannot be negative");
    }
    if note.chars().count() > 200 {
        return invalid("note must be at most 200 characters");
    }
    let date = check_date(date)?;
    let latest: Option<String> = conn
        .query_row(
            "SELECT MAX(valuation_date) FROM account_valuations WHERE account_id = ?1 AND voided = 0",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if latest.as_deref().is_some_and(|l| date.as_str() < l) {
        return invalid(format!(
            "there is already a valuation dated {}; enter valuations in date order (void the later one to correct an earlier date)",
            latest.unwrap_or_default()
        ));
    }
    let equity = valuation_account(conn)?;
    let tx = conn.transaction()?;
    let delta = value
        .minor()
        .checked_sub(balance_on(&tx, account_id, &date)?)
        .ok_or_else(|| LedgerError::Validation("amount out of range".into()))?;
    let entry_id = if delta != 0 {
        let d = Money::new(cur, delta);
        let memo = if note.trim().is_empty() {
            "Valuation".to_string()
        } else {
            format!("Valuation: {}", note.trim())
        };
        Some(post_entry_tx(
            &tx,
            &NewEntry {
                date: date.clone(),
                posted_date: None,
                kind: EntryKind::Adjustment,
                payee: None,
                memo,
                reference: String::new(),
                exchange_rate: None,
                classification: Classification::Personal,
                tags: vec![],
                postings: vec![
                    NewPosting {
                        account_id,
                        amount: d,
                        memo: String::new(),
                        status: Status::Cleared,
                    },
                    NewPosting {
                        account_id: equity,
                        amount: d.checked_neg()?,
                        memo: String::new(),
                        status: Status::Pending,
                    },
                ],
            },
        )?)
    } else {
        None
    };
    tx.execute(
        "INSERT INTO account_valuations (account_id, valuation_date, value_minor, delta_minor, note, entry_id, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![account_id, date, value.minor(), delta, note.trim(), entry_id, now_rfc3339()],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Valuation {
        id,
        account_id,
        date,
        value,
        delta: Money::new(cur, delta),
        note: note.trim().to_string(),
        entry_id,
        voided: false,
    })
}

pub fn list(conn: &Connection, account_id: AccountId) -> Result<Vec<Valuation>> {
    let a = get_account(conn, account_id)?;
    let cur = a
        .currency
        .ok_or_else(|| LedgerError::Validation("account has no currency".into()))?;
    let mut stmt = conn.prepare(
        "SELECT id, valuation_date, value_minor, delta_minor, note, entry_id, voided FROM account_valuations
         WHERE account_id = ?1 ORDER BY valuation_date DESC, id DESC",
    )?;
    let rows = stmt
        .query_map([account_id], |r| {
            Ok(Valuation {
                id: r.get(0)?,
                account_id,
                date: r.get(1)?,
                value: Money::new(cur, r.get(2)?),
                delta: Money::new(cur, r.get(3)?),
                note: r.get(4)?,
                entry_id: r.get(5)?,
                voided: r.get::<_, i64>(6)? != 0,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// Undo the most recent valuation of an account (its adjustment is reversed, not deleted).
pub fn void_latest(conn: &mut Connection, valuation_id: i64, reason: &str) -> Result<()> {
    if reason.trim().is_empty() {
        return invalid("give a reason; it is recorded in the audit log");
    }
    let (account_id, entry_id, voided): (AccountId, Option<EntryId>, i64) = conn
        .query_row(
            "SELECT account_id, entry_id, voided FROM account_valuations WHERE id = ?1",
            [valuation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("valuation #{valuation_id}")))?;
    if voided != 0 {
        return invalid("this valuation was already voided");
    }
    let latest: i64 = conn.query_row(
        "SELECT id FROM account_valuations WHERE account_id = ?1 AND voided = 0 ORDER BY valuation_date DESC, id DESC LIMIT 1",
        [account_id],
        |r| r.get(0),
    )?;
    if latest != valuation_id {
        return invalid("only the most recent valuation can be voided; void the later ones first");
    }
    let tx = conn.transaction()?;
    if let Some(e) = entry_id {
        void_entry_tx(&tx, e, &format!("valuation voided: {}", reason.trim()))?;
    }
    tx.execute(
        "UPDATE account_valuations SET voided = 1 WHERE id = ?1",
        [valuation_id],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'valuation_voided', ?2)",
        params![
            now_rfc3339(),
            format!("valuation #{valuation_id}. Reason: {}", reason.trim())
        ],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetRow {
    pub account_id: AccountId,
    pub name: String,
    pub subtype: String,
    pub balance: Money,
    pub last_valuation_date: Option<String>,
    pub last_value: Option<Money>,
}

/// Non-cash asset accounts with their ledger balance and latest valuation.
pub fn assets_overview(conn: &Connection) -> Result<Vec<AssetRow>> {
    let mut out = vec![];
    for b in account_balances(conn, None)? {
        if b.kind != AccountKind::Asset
            || CASH_SUBTYPES.contains(&b.subtype.as_str())
            || b.subtype == "receivable"
        {
            continue;
        }
        let a = get_account(conn, b.account_id)?;
        if a.is_archived {
            continue;
        }
        let last = list(conn, b.account_id)?.into_iter().find(|v| !v.voided);
        out.push(AssetRow {
            account_id: b.account_id,
            name: a.name,
            subtype: a.subtype,
            balance: b.ledger,
            last_valuation_date: last.as_ref().map(|v| v.date.clone()),
            last_value: last.map(|v| v.value),
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------ net worth history

pub const GROUPS: [&str; 4] = ["Cash", "Investments", "Property and other", "Liabilities"];

fn group_of(kind: AccountKind, subtype: &str) -> usize {
    if kind == AccountKind::Liability {
        3
    } else if CASH_SUBTYPES.contains(&subtype) {
        0
    } else if ["investment", "brokerage", "retirement", "crypto"].contains(&subtype) {
        1
    } else {
        2
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct NwPoint {
    pub month: String,
    pub assets: Money,
    pub liabilities_owed: Money,
    pub net_worth: Money,
    /// Cash, Investments, Property and other, Liabilities (owed, positive).
    pub groups: Vec<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetWorthHistory {
    pub groups: Vec<String>,
    pub points: Vec<NwPoint>,
    /// Currency pairs with no rate on some month-end: those amounts are left out, not guessed.
    pub missing_rates: Vec<String>,
}

/// Month-end net worth for the `months` months ending with the month of `end_date`,
/// valued in `reporting` at each month-end's rate, with a breakdown by kind of asset.
pub fn net_worth_history(
    conn: &Connection,
    reporting: Currency,
    end_date: &str,
    months: u32,
) -> Result<NetWorthHistory> {
    let end = check_date(end_date)?;
    let end_ym = end.get(..7).unwrap_or_default().to_string();
    let n = i64::from(months.clamp(1, 120));
    let first_ym = ym_add(&end_ym, -(n - 1))?;
    let yms = ym_range(&first_ym, &end_ym)?;
    let (first_start, _) = month_range(&first_ym)?;
    let (_, last_end) = month_range(&end_ym)?;

    // Baseline per account just before the window, then one scan of the window.
    let day_before = parse_date(&first_start)?
        .previous_day()
        .map(|d| format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day()))
        .unwrap_or_default();
    let mut meta: HashMap<AccountId, (usize, Currency)> = HashMap::new();
    let mut cum: BTreeMap<AccountId, i64> = BTreeMap::new();
    for b in account_balances(conn, Some(&day_before))?
        .into_iter()
        .filter(|b| b.include_in_networth)
    {
        meta.insert(b.account_id, (group_of(b.kind, &b.subtype), b.currency));
        cum.insert(b.account_id, b.ledger.minor());
    }
    let mut stmt = conn.prepare(
        "SELECT substr(entry_date, 1, 7), account_id, SUM(amount_minor) FROM postings
         WHERE entry_date BETWEEN ?1 AND ?2 GROUP BY 1, 2 ORDER BY 1",
    )?;
    let rows: Vec<(String, AccountId, i64)> = stmt
        .query_map([&first_start, &last_end], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<std::result::Result<_, _>>()?;

    let mut missing: Vec<String> = vec![];
    let mut rate_cache: HashMap<(Currency, String), Option<rust_decimal::Decimal>> = HashMap::new();
    let mut points = vec![];
    let mut idx = 0;
    for ym in yms {
        while let Some((mo, acct, sum)) = rows.get(idx) {
            if mo.as_str() > ym.as_str() {
                break;
            }
            idx += 1;
            if meta.contains_key(acct) {
                *cum.entry(*acct).or_default() += *sum;
            }
        }
        let (_, to) = month_range(&ym)?;
        let mut totals = [0i64; 4];
        for (acct, minor) in &cum {
            let Some((g, cur)) = meta.get(acct) else {
                continue;
            };
            if *minor == 0 {
                continue;
            }
            let signed = if *g == 3 { -*minor } else { *minor };
            let value = if *cur == reporting {
                signed
            } else {
                let rate = match rate_cache.get(&(*cur, to.clone())) {
                    Some(r) => *r,
                    None => {
                        let r = rates::rate_on(conn, *cur, reporting, &to)?.map(|i| i.rate);
                        rate_cache.insert((*cur, to.clone()), r);
                        r
                    }
                };
                match rate {
                    Some(r) => Money::new(*cur, signed)
                        .convert(reporting, r, POLICY)?
                        .minor(),
                    None => {
                        let pair = format!("{cur}->{reporting}");
                        if !missing.contains(&pair) {
                            missing.push(pair);
                        }
                        continue;
                    }
                }
            };
            if let Some(t) = totals.get_mut(*g) {
                *t = t
                    .checked_add(value)
                    .ok_or_else(|| LedgerError::Validation("amount out of range".into()))?;
            }
        }
        let assets: i64 = totals.iter().take(3).sum();
        let owed = totals.get(3).copied().unwrap_or(0);
        points.push(NwPoint {
            month: ym,
            assets: Money::new(reporting, assets),
            liabilities_owed: Money::new(reporting, owed),
            net_worth: Money::new(reporting, assets - owed),
            groups: totals.iter().map(|t| Money::new(reporting, *t)).collect(),
        });
    }
    Ok(NetWorthHistory {
        groups: GROUPS.iter().map(|g| (*g).to_string()).collect(),
        points,
        missing_rates: missing,
    })
}
