//! Recurring bills, income and subscriptions.
//!
//! * A schedule only *plans*. Each due date becomes a **pending occurrence** (a draft). It is not a
//!   payment until a real transaction is recorded via `confirm` (or `auto_post` for schedules the
//!   user explicitly approved). The app never initiates bank payments.
//! * Idempotency: every occurrence has the key `"<schedule uuid>:<due date>"` (UNIQUE), so
//!   regenerating can never duplicate a draft or a posted transaction.
//! * Dates are calendar dates without time zones; "today" is supplied by the caller.
//! * Month-end policy: month-based cadences keep the anchor's day-of-month and clamp to the last day
//!   of shorter months, always computed from the anchor (Jan 31 → Feb 28/29 → Mar 31 → Apr 30 …).
//! * Missed occurrences stay `pending` (shown overdue); generation looks back at most 60 days.

use crate::accounts::get_account;
use crate::dateutil::*;
use crate::error::{invalid, LedgerError, Result};
use crate::journal::post_entry_tx;
use crate::rates;
use crate::tx::{build_categorized, build_transfer, CategorizedTx, TransferTx};
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use time::Date;

const LOOKBACK_DAYS: i64 = 60;
pub const FREQUENCIES: &[&str] = &[
    "daily",
    "weekly",
    "biweekly",
    "monthly",
    "quarterly",
    "annual",
    "custom",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Days(i64),
    Months(i64),
}

pub fn step_of(frequency: &str, every_n: i64, unit: Option<&str>) -> Result<Step> {
    Ok(match frequency {
        "daily" => Step::Days(1),
        "weekly" => Step::Days(7),
        "biweekly" => Step::Days(14),
        "monthly" => Step::Months(1),
        "quarterly" => Step::Months(3),
        "annual" => Step::Months(12),
        "custom" => match unit {
            Some("day") => Step::Days(every_n),
            Some("week") => Step::Days(7 * every_n),
            Some("month") => Step::Months(every_n),
            Some("year") => Step::Months(12 * every_n),
            _ => return invalid("custom schedules need a unit (day, week, month, year)"),
        },
        other => return invalid(format!("unknown frequency {other:?}")),
    })
}

fn nth(anchor: Date, step: Step, k: i64) -> Result<Date> {
    match step {
        Step::Days(d) => add_days(anchor, d * k),
        Step::Months(m) => add_months_clamped(anchor, m * k),
    }
}

/// All due dates within [from, to], honouring the end date. Pure function.
pub fn due_dates(
    anchor: Date,
    step: Step,
    end: Option<Date>,
    from: Date,
    to: Date,
) -> Result<Vec<Date>> {
    let k0 = match step {
        Step::Days(d) => ((from - anchor).whole_days() / d).max(0),
        Step::Months(m) => {
            let months = (i64::from(from.year()) - i64::from(anchor.year())) * 12
                + i64::from(u8::from(from.month()))
                - i64::from(u8::from(anchor.month()));
            (months / m - 1).max(0)
        }
    };
    let mut out = vec![];
    for k in k0..k0 + 20_000 {
        let d = nth(anchor, step, k)?;
        if d > to || end.is_some_and(|e| d > e) {
            break;
        }
        if d >= from {
            out.push(d);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewSchedule {
    pub name: String,
    pub kind: String,
    pub account_id: AccountId,
    pub to_account_id: Option<AccountId>,
    pub category_id: Option<AccountId>,
    pub payee: String,
    pub amount: Money,
    pub variable: bool,
    pub frequency: String,
    pub every_n: i64,
    pub custom_unit: Option<String>,
    pub anchor_date: String,
    pub end_date: Option<String>,
    pub auto_post: bool,
    pub reminder_days: i64,
    pub is_subscription: bool,
    pub classification: String,
    pub memo: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Schedule {
    pub id: i64,
    pub uuid: String,
    pub name: String,
    pub kind: String,
    pub account_id: AccountId,
    pub to_account_id: Option<AccountId>,
    pub category_id: Option<AccountId>,
    pub payee: String,
    pub amount: Money,
    pub variable: bool,
    pub frequency: String,
    pub every_n: i64,
    pub custom_unit: Option<String>,
    pub anchor_date: String,
    pub end_date: Option<String>,
    pub status: String,
    pub auto_post: bool,
    pub reminder_days: i64,
    pub is_subscription: bool,
    pub classification: String,
    pub memo: String,
}

const COLS: &str = "id, uuid, name, kind, account_id, to_account_id, category_id, payee, amount_minor, currency, variable, frequency, every_n,
    custom_unit, anchor_date, end_date, status, auto_post, reminder_days, is_subscription, classification, memo";

fn row_to_schedule(r: &rusqlite::Row) -> rusqlite::Result<Schedule> {
    let cur: String = r.get(9)?;
    let currency = Currency::new(&cur).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            9,
            rusqlite::types::Type::Text,
            e.to_string().into(),
        )
    })?;
    Ok(Schedule {
        id: r.get(0)?,
        uuid: r.get(1)?,
        name: r.get(2)?,
        kind: r.get(3)?,
        account_id: r.get(4)?,
        to_account_id: r.get(5)?,
        category_id: r.get(6)?,
        payee: r.get(7)?,
        amount: Money::new(currency, r.get(8)?),
        variable: r.get::<_, i64>(10)? != 0,
        frequency: r.get(11)?,
        every_n: r.get(12)?,
        custom_unit: r.get(13)?,
        anchor_date: r.get(14)?,
        end_date: r.get(15)?,
        status: r.get(16)?,
        auto_post: r.get::<_, i64>(17)? != 0,
        reminder_days: r.get(18)?,
        is_subscription: r.get::<_, i64>(19)? != 0,
        classification: r.get(20)?,
        memo: r.get(21)?,
    })
}

pub fn get_schedule(conn: &Connection, id: i64) -> Result<Schedule> {
    conn.query_row(
        &format!("SELECT {COLS} FROM recurring_schedules WHERE id = ?1"),
        [id],
        row_to_schedule,
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("schedule #{id}")))
}

pub fn list_schedules(conn: &Connection, include_cancelled: bool) -> Result<Vec<Schedule>> {
    let sql = format!(
        "SELECT {COLS} FROM recurring_schedules {} ORDER BY lower(name)",
        if include_cancelled {
            ""
        } else {
            "WHERE status <> 'cancelled'"
        }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], row_to_schedule)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn create_schedule(conn: &Connection, s: &NewSchedule) -> Result<i64> {
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("schedule name must be 1-120 characters");
    }
    if !["expense", "income", "transfer"].contains(&s.kind.as_str()) {
        return invalid("kind must be expense, income or transfer");
    }
    if s.amount.minor() <= 0 {
        return invalid("amount must be greater than zero");
    }
    if !FREQUENCIES.contains(&s.frequency.as_str()) {
        return invalid("unknown frequency");
    }
    if !(1..=366).contains(&s.every_n) || !(0..=60).contains(&s.reminder_days) {
        return invalid("interval must be 1-366 and reminder 0-60 days");
    }
    let every = if s.frequency == "custom" {
        s.every_n
    } else {
        1
    };
    step_of(&s.frequency, every, s.custom_unit.as_deref())?;
    let anchor = check_date(&s.anchor_date)?;
    let end = s.end_date.as_deref().map(check_date).transpose()?;
    if end.as_deref().is_some_and(|e| e < anchor.as_str()) {
        return invalid("end date is before the first due date");
    }
    if !["personal", "business"].contains(&s.classification.as_str()) {
        return invalid("classification must be personal or business");
    }
    let acct = get_account(conn, s.account_id)?;
    if !acct.kind.is_real() || acct.currency != Some(s.amount.currency()) {
        return invalid("the account must be an asset or liability in the schedule's currency");
    }
    match s.kind.as_str() {
        "transfer" => {
            let to = get_account(
                conn,
                s.to_account_id.ok_or_else(|| {
                    LedgerError::Validation("choose the destination account".into())
                })?,
            )?;
            if !to.kind.is_real() || to.currency != acct.currency || to.id == acct.id {
                return invalid(
                    "a recurring transfer needs two different accounts in the same currency",
                );
            }
        }
        k => {
            let cat = get_account(
                conn,
                s.category_id
                    .ok_or_else(|| LedgerError::Validation("choose a category".into()))?,
            )?;
            let want = if k == "income" {
                AccountKind::Income
            } else {
                AccountKind::Expense
            };
            if cat.kind != want {
                return invalid(format!("category must be an {} category", want.as_str()));
            }
        }
    }
    conn.execute(
        "INSERT INTO recurring_schedules (uuid, name, kind, account_id, to_account_id, category_id, payee, amount_minor, currency, variable,
            frequency, every_n, custom_unit, anchor_date, end_date, auto_post, reminder_days, is_subscription, classification, memo, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
        params![
            new_uuid(), name, s.kind, s.account_id, if s.kind == "transfer" { s.to_account_id } else { None }, if s.kind == "transfer" { None } else { s.category_id },
            s.payee.trim(), s.amount.minor(), s.amount.currency().code(), i64::from(s.variable), s.frequency, every,
            if s.frequency == "custom" { s.custom_unit.clone() } else { None }, anchor, end, i64::from(s.auto_post), s.reminder_days,
            i64::from(s.is_subscription), s.classification, s.memo, now_rfc3339()
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

#[derive(Debug, Clone, Deserialize)]
pub struct SchedulePatch {
    pub name: Option<String>,
    pub payee: Option<String>,
    pub memo: Option<String>,
    pub variable: Option<bool>,
    pub auto_post: Option<bool>,
    pub reminder_days: Option<i64>,
    pub is_subscription: Option<bool>,
    pub end_date: Option<String>,
}

/// Cadence/anchor/accounts are not editable (cancel and recreate instead) so history stays truthful.
pub fn update_schedule(conn: &Connection, id: i64, p: &SchedulePatch) -> Result<()> {
    let s = get_schedule(conn, id)?;
    let name = p.name.as_deref().map(str::trim).unwrap_or(&s.name);
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("schedule name must be 1-120 characters");
    }
    let rd = p.reminder_days.unwrap_or(s.reminder_days);
    if !(0..=60).contains(&rd) {
        return invalid("reminder must be 0-60 days");
    }
    let end = match p.end_date.as_deref() {
        Some("") => None,
        Some(e) => Some(check_date(e)?),
        None => s.end_date.clone(),
    };
    if end.as_deref().is_some_and(|e| e < s.anchor_date.as_str()) {
        return invalid("end date is before the first due date");
    }
    conn.execute(
        "UPDATE recurring_schedules SET name=?2, payee=?3, memo=?4, variable=?5, auto_post=?6, reminder_days=?7, is_subscription=?8, end_date=?9 WHERE id=?1",
        params![id, name, p.payee.as_deref().map(str::trim).unwrap_or(&s.payee), p.memo.as_ref().unwrap_or(&s.memo), i64::from(p.variable.unwrap_or(s.variable)), i64::from(p.auto_post.unwrap_or(s.auto_post)), rd, i64::from(p.is_subscription.unwrap_or(s.is_subscription)), end],
    )?;
    Ok(())
}

/// pause / resume / cancel. Pausing or cancelling removes only *future pending drafts*
/// (never posted transactions).
pub fn set_status(conn: &Connection, id: i64, status: &str, today: &str) -> Result<()> {
    if !["active", "paused", "cancelled"].contains(&status) {
        return invalid("status must be active, paused or cancelled");
    }
    let s = get_schedule(conn, id)?;
    if s.status == "cancelled" {
        return invalid("a cancelled schedule cannot be changed");
    }
    conn.execute(
        "UPDATE recurring_schedules SET status = ?2 WHERE id = ?1",
        (id, status),
    )?;
    if status != "active" {
        conn.execute("DELETE FROM scheduled_occurrences WHERE schedule_id = ?1 AND status = 'pending' AND due_date > ?2", (id, check_date(today)?))?;
    }
    Ok(())
}

pub(crate) fn price_on(conn: &Connection, s: &Schedule, due: &str) -> Result<i64> {
    let p: Option<i64> = conn
        .query_row("SELECT amount_minor FROM schedule_price_changes WHERE schedule_id = ?1 AND effective_date <= ?2 ORDER BY effective_date DESC LIMIT 1", params![s.id, due], |r| r.get(0))
        .optional()?;
    Ok(p.unwrap_or(s.amount.minor()))
}

/// Record a subscription price change; pending drafts on/after the date are updated.
pub fn add_price_change(
    conn: &Connection,
    schedule_id: i64,
    effective_date: &str,
    new_amount: Money,
) -> Result<()> {
    let s = get_schedule(conn, schedule_id)?;
    if new_amount.currency() != s.amount.currency() || new_amount.minor() <= 0 {
        return invalid("price must be positive and in the schedule's currency");
    }
    let d = check_date(effective_date)?;
    conn.execute(
        "INSERT INTO schedule_price_changes (schedule_id, effective_date, amount_minor) VALUES (?1,?2,?3)
         ON CONFLICT(schedule_id, effective_date) DO UPDATE SET amount_minor = excluded.amount_minor",
        params![schedule_id, d, new_amount.minor()],
    )?;
    let sched = get_schedule(conn, schedule_id)?;
    let mut stmt = conn.prepare("SELECT id, due_date FROM scheduled_occurrences WHERE schedule_id = ?1 AND status = 'pending' AND due_date >= ?2")?;
    let rows: Vec<(i64, String)> = stmt
        .query_map(params![schedule_id, d], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (id, due) in rows {
        conn.execute(
            "UPDATE scheduled_occurrences SET amount_minor = ?2 WHERE id = ?1",
            (id, price_on(conn, &sched, &due)?),
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GenReport {
    pub created: usize,
    pub auto_posted: usize,
    pub failures: Vec<String>,
}

/// Create any missing drafts up to `today + horizon_days`, then auto-post approved schedules that are due.
/// Idempotent: safe to call on every launch and refresh.
pub fn generate(conn: &mut Connection, today: &str, horizon_days: i64) -> Result<GenReport> {
    let today_s = check_date(today)?;
    let today_d = parse_date(&today_s)?;
    let lower = add_days(today_d, -LOOKBACK_DAYS)?;
    let upper = add_days(today_d, horizon_days.clamp(0, 800))?;
    let mut report = GenReport::default();
    let schedules: Vec<Schedule> = list_schedules(conn, false)?
        .into_iter()
        .filter(|s| s.status == "active")
        .collect();
    for s in &schedules {
        let step = step_of(&s.frequency, s.every_n, s.custom_unit.as_deref())?;
        let anchor = parse_date(&s.anchor_date)?;
        let end = s.end_date.as_deref().map(parse_date).transpose()?;
        for d in due_dates(anchor, step, end, lower.max(anchor), upper)? {
            let due = fmt(d);
            let n = conn.execute(
                "INSERT OR IGNORE INTO scheduled_occurrences (schedule_id, due_date, idempotency_key, amount_minor, created_at) VALUES (?1,?2,?3,?4,?5)",
                params![s.id, due, format!("{}:{}", s.uuid, due), price_on(conn, s, &due)?, now_rfc3339()],
            )?;
            report.created += n;
        }
    }
    for s in schedules.iter().filter(|s| s.auto_post && !s.variable) {
        let ids: Vec<i64> = {
            let mut stmt = conn.prepare("SELECT id FROM scheduled_occurrences WHERE schedule_id = ?1 AND status = 'pending' AND due_date <= ?2 AND (snoozed_until IS NULL OR snoozed_until <= ?2) ORDER BY due_date")?;
            let v = stmt
                .query_map(params![s.id, today_s], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            v
        };
        for id in ids {
            match confirm(conn, id, None, None) {
                Ok(_) => report.auto_posted += 1,
                Err(e) => report.failures.push(format!("{}: {e}", s.name)),
            }
        }
    }
    Ok(report)
}

struct Occ {
    schedule_id: i64,
    due: String,
    key: String,
    status: String,
    amount: i64,
}

/// Post the real transaction for a draft occurrence, atomically with marking it posted.
/// `date` defaults to the due date; `amount` is required for variable schedules.
pub fn confirm(
    conn: &mut Connection,
    occurrence_id: i64,
    date: Option<&str>,
    amount: Option<Money>,
) -> Result<EntryId> {
    let occ: Occ = conn
        .query_row("SELECT schedule_id, due_date, idempotency_key, status, amount_minor FROM scheduled_occurrences WHERE id = ?1", [occurrence_id], |r| {
            Ok(Occ { schedule_id: r.get(0)?, due: r.get(1)?, key: r.get(2)?, status: r.get(3)?, amount: r.get(4)? })
        })
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("scheduled item #{occurrence_id}")))?;
    if occ.status != "pending" {
        return invalid(format!("this item is already {}", occ.status));
    }
    let s = get_schedule(conn, occ.schedule_id)?;
    if s.status == "cancelled" {
        return invalid("this schedule is cancelled");
    }
    let amount = match amount {
        Some(a) => {
            if a.currency() != s.amount.currency() || a.minor() <= 0 {
                return invalid("amount must be positive and in the schedule's currency");
            }
            a
        }
        None if s.variable => return invalid("this bill varies; enter the actual amount"),
        None => Money::new(s.amount.currency(), occ.amount),
    };
    let date = check_date(date.unwrap_or(&occ.due))?;
    let meta = Meta {
        date,
        posted_date: None,
        payee: (!s.payee.is_empty()).then(|| s.payee.clone()),
        memo: if s.memo.is_empty() {
            s.name.clone()
        } else {
            s.memo.clone()
        },
        reference: occ.key.clone(),
        tags: vec![],
        classification: if s.classification == "business" {
            Classification::Business
        } else {
            Classification::Personal
        },
        status: Status::Pending,
    };
    let tx = conn.transaction()?;
    let entry = if s.kind == "transfer" {
        build_transfer(
            &tx,
            &TransferTx {
                meta,
                from_account: s.account_id,
                to_account: s.to_account_id.unwrap_or(0),
                amount,
            },
        )?
    } else {
        let (kind, cat) = (
            if s.kind == "income" {
                EntryKind::Income
            } else {
                EntryKind::Expense
            },
            s.category_id.unwrap_or(0),
        );
        build_categorized(
            &tx,
            &CategorizedTx {
                meta,
                account_id: s.account_id,
                splits: vec![Split {
                    category_id: cat,
                    amount,
                    memo: String::new(),
                }],
            },
            kind,
        )?
    };
    let id = post_entry_tx(&tx, &entry)?;
    tx.execute("UPDATE scheduled_occurrences SET status='posted', entry_id=?2, amount_minor=?3 WHERE id=?1", params![occurrence_id, id, amount.minor()])?;
    tx.commit()?;
    Ok(id)
}

pub fn skip(conn: &Connection, occurrence_id: i64) -> Result<()> {
    let n = conn.execute(
        "UPDATE scheduled_occurrences SET status='skipped' WHERE id=?1 AND status='pending'",
        [occurrence_id],
    )?;
    if n == 0 {
        return invalid("only pending items can be skipped");
    }
    Ok(())
}

pub fn snooze(conn: &Connection, occurrence_id: i64, until: &str) -> Result<()> {
    let n = conn.execute(
        "UPDATE scheduled_occurrences SET snoozed_until=?2 WHERE id=?1 AND status='pending'",
        (occurrence_id, check_date(until)?),
    )?;
    if n == 0 {
        return invalid("only pending items can be snoozed");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Occurrence {
    pub id: i64,
    pub schedule_id: i64,
    pub name: String,
    pub kind: String,
    pub due_date: String,
    pub amount: Money,
    pub status: String,
    pub payee: String,
    pub account_name: String,
    pub to_account_name: Option<String>,
    pub category_name: Option<String>,
    pub variable: bool,
    pub auto_post: bool,
    pub is_subscription: bool,
    pub snoozed_until: Option<String>,
    pub entry_id: Option<EntryId>,
    pub overdue: bool,
    pub due_soon: bool,
}

/// Drafts and history in [from, to], after making sure drafts exist (idempotent generation).
pub fn occurrences(
    conn: &mut Connection,
    from: &str,
    to: &str,
    today: &str,
) -> Result<Vec<Occurrence>> {
    let (from, to, today_s) = (check_date(from)?, check_date(to)?, check_date(today)?);
    let horizon = (parse_date(&to)? - parse_date(&today_s)?)
        .whole_days()
        .max(0);
    generate(conn, &today_s, horizon.max(90))?;
    let mut stmt = conn.prepare(
        "SELECT o.id, o.schedule_id, s.name, s.kind, o.due_date, o.amount_minor, s.currency, o.status, s.payee, a.name, ta.name, c.name,
                s.variable, s.auto_post, s.is_subscription, o.snoozed_until, o.entry_id, s.reminder_days
         FROM scheduled_occurrences o JOIN recurring_schedules s ON s.id = o.schedule_id
         JOIN accounts a ON a.id = s.account_id LEFT JOIN accounts ta ON ta.id = s.to_account_id LEFT JOIN accounts c ON c.id = s.category_id
         WHERE o.due_date BETWEEN ?1 AND ?2 AND s.status <> 'cancelled' ORDER BY o.due_date, o.id",
    )?;
    type Raw = (
        i64,
        i64,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        i64,
        i64,
        i64,
        Option<String>,
        Option<i64>,
        i64,
    );
    let raw: Vec<Raw> = stmt
        .query_map([&from, &to], |r| {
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
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
                r.get(14)?,
                r.get(15)?,
                r.get(16)?,
                r.get(17)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let today_d = parse_date(&today_s)?;
    raw.into_iter()
        .map(
            |(
                id,
                sid,
                name,
                kind,
                due,
                amt,
                cur,
                status,
                payee,
                acct,
                to_acct,
                cat,
                var,
                auto,
                sub,
                snz,
                entry,
                rem,
            )| {
                let pending = status == "pending";
                let due_d = parse_date(&due)?;
                let snoozed = snz.as_deref().is_some_and(|s| s > today_s.as_str());
                Ok(Occurrence {
                    id,
                    schedule_id: sid,
                    name,
                    kind,
                    due_date: due,
                    amount: Money::new(Currency::new(&cur)?, amt),
                    status,
                    payee,
                    account_name: acct,
                    to_account_name: to_acct,
                    category_name: cat,
                    variable: var != 0,
                    auto_post: auto != 0,
                    is_subscription: sub != 0,
                    snoozed_until: snz,
                    entry_id: entry,
                    overdue: pending && due_d < today_d && !snoozed,
                    due_soon: pending
                        && !snoozed
                        && due_d >= today_d
                        && (due_d - today_d).whole_days() <= rem,
                })
            },
        )
        .collect()
}

// ------------------------------------------------------------ subscriptions

#[derive(Debug, Clone, Serialize)]
pub struct PriceChange {
    pub effective_date: String,
    pub amount: Money,
    pub previous: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionRow {
    pub schedule_id: i64,
    pub name: String,
    pub payee: String,
    pub amount: Money,
    pub frequency: String,
    pub monthly: Money,
    pub annual: Money,
    pub next_due: Option<String>,
    pub price_changes: Vec<PriceChange>,
    pub latest_increase_pct: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    pub reason: String,
    pub schedule_ids: Vec<i64>,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionSummary {
    pub rows: Vec<SubscriptionRow>,
    pub monthly_total: Money,
    pub annual_total: Money,
    pub renewals_next_30_days: usize,
    pub duplicates: Vec<DuplicateGroup>,
    pub missing_rates: Vec<String>,
}

fn per_year(step: Step) -> Decimal {
    match step {
        Step::Days(d) => Decimal::from(365) / Decimal::from(d),
        Step::Months(m) => Decimal::from(12) / Decimal::from(m),
    }
}

fn scaled(amount: Money, factor: Decimal) -> Result<Money> {
    Ok(amount.checked_mul_decimal(factor, RoundingPolicy::HalfEven)?)
}

pub fn next_due_after(s: &Schedule, today: &str) -> Result<Option<String>> {
    let step = step_of(&s.frequency, s.every_n, s.custom_unit.as_deref())?;
    let (anchor, t) = (parse_date(&s.anchor_date)?, parse_date(today)?);
    let end = s.end_date.as_deref().map(parse_date).transpose()?;
    let to = add_days(t, 3 * 366 + 1)?;
    Ok(due_dates(anchor, step, end, t.max(anchor), to)?
        .first()
        .map(|d| fmt(*d)))
}

pub fn subscriptions(
    conn: &Connection,
    reporting: Currency,
    today: &str,
) -> Result<SubscriptionSummary> {
    let today = check_date(today)?;
    let subs: Vec<Schedule> = list_schedules(conn, false)?
        .into_iter()
        .filter(|s| s.is_subscription && s.kind == "expense" && s.status == "active")
        .collect();
    let mut rows = vec![];
    let (mut monthly_total, mut annual_total) = (Money::zero(reporting), Money::zero(reporting));
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut renewals = 0;
    let horizon = fmt(add_days(parse_date(&today)?, 30)?);
    for s in &subs {
        let step = step_of(&s.frequency, s.every_n, s.custom_unit.as_deref())?;
        let current = Money::new(s.amount.currency(), price_on(conn, s, &today)?);
        let (monthly, annual) = (
            scaled(current, per_year(step) / Decimal::from(12))?,
            scaled(current, per_year(step))?,
        );
        match (
            rates::convert(conn, monthly, reporting, &today, RoundingPolicy::HalfEven)?,
            rates::convert(conn, annual, reporting, &today, RoundingPolicy::HalfEven)?,
        ) {
            (Some(m), Some(a)) => {
                monthly_total = monthly_total.checked_add(m)?;
                annual_total = annual_total.checked_add(a)?;
            }
            _ => {
                missing.insert(format!("{}->{}", s.amount.currency(), reporting));
            }
        }
        let next = next_due_after(s, &today)?;
        if next.as_deref().is_some_and(|n| n <= horizon.as_str()) {
            renewals += 1;
        }
        let mut stmt = conn.prepare("SELECT effective_date, amount_minor FROM schedule_price_changes WHERE schedule_id = ?1 ORDER BY effective_date")?;
        let changes: Vec<(String, i64)> = stmt
            .query_map([s.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let mut prev = s.amount.minor();
        let mut price_changes = vec![];
        for (d, a) in changes {
            price_changes.push(PriceChange {
                effective_date: d,
                amount: Money::new(s.amount.currency(), a),
                previous: Money::new(s.amount.currency(), prev),
            });
            prev = a;
        }
        let latest_increase_pct = price_changes
            .last()
            .filter(|c| c.amount.minor() > c.previous.minor())
            .map(|c| {
                ((Decimal::from(c.amount.minor() - c.previous.minor())) * Decimal::from(100)
                    / Decimal::from(c.previous.minor()))
                .round_dp(1)
            });
        rows.push(SubscriptionRow {
            schedule_id: s.id,
            name: s.name.clone(),
            payee: s.payee.clone(),
            amount: current,
            frequency: s.frequency.clone(),
            monthly,
            annual,
            next_due: next,
            price_changes,
            latest_increase_pct,
        });
    }
    // potential duplicates: same normalised payee (or name when no payee) across active subscriptions
    let mut groups: BTreeMap<String, Vec<&Schedule>> = BTreeMap::new();
    for s in &subs {
        let key = crate::journal::normalize_payee(if s.payee.is_empty() {
            &s.name
        } else {
            &s.payee
        });
        groups.entry(key).or_default().push(s);
    }
    let duplicates = groups
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|g| DuplicateGroup {
            reason: "same payee or name".into(),
            schedule_ids: g.iter().map(|s| s.id).collect(),
            names: g.iter().map(|s| s.name.clone()).collect(),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.monthly
            .minor()
            .cmp(&a.monthly.minor())
            .then(a.name.cmp(&b.name))
    });
    Ok(SubscriptionSummary {
        rows,
        monthly_total,
        annual_total,
        renewals_next_30_days: renewals,
        duplicates,
        missing_rates: missing.into_iter().collect(),
    })
}

// ------------------------------------------------------------- detection

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub payee: String,
    pub frequency: String,
    pub occurrences: usize,
    pub typical_amount: Money,
    pub variable: bool,
    pub last_date: String,
    pub next_due: String,
    pub account_id: AccountId,
    pub category_id: AccountId,
}

fn classify_gap(gaps: &[i64]) -> Option<&'static str> {
    let mut sorted = gaps.to_vec();
    sorted.sort_unstable();
    let median = *sorted.get(sorted.len() / 2)?;
    let (name, lo, hi) = match median {
        6..=8 => ("weekly", 6, 8),
        13..=15 => ("biweekly", 12, 16),
        27..=33 => ("monthly", 26, 35),
        84..=97 => ("quarterly", 82, 99),
        350..=380 => ("annual", 345, 385),
        _ => return None,
    };
    gaps.iter().all(|g| (lo..=hi).contains(g)).then_some(name)
}

/// Suggest recurring payments from history (payees paid ≥3 times at regular intervals) that
/// have no schedule yet. Suggestions only: nothing is created automatically.
pub fn detect(conn: &Connection, today: &str) -> Result<Vec<Candidate>> {
    let today_d = parse_date(today)?;
    let since = fmt(add_days(today_d, -800)?);
    let mut stmt = conn.prepare(
        "SELECT e.payee_id, py.name, e.entry_date,
                SUM(CASE WHEN a.kind = 'expense' THEN p.amount_minor ELSE 0 END),
                MAX(CASE WHEN a.kind IN ('asset','liability') THEN a.id END),
                MAX(CASE WHEN a.kind = 'expense' THEN a.id END),
                MAX(CASE WHEN a.kind = 'expense' THEN p.currency END)
         FROM journal_entries e JOIN payees py ON py.id = e.payee_id
         JOIN postings p ON p.entry_id = e.id JOIN accounts a ON a.id = p.account_id
         WHERE e.kind = 'expense' AND e.voided_by_entry_id IS NULL AND e.entry_date >= ?1
         GROUP BY e.id HAVING 4 > 0 AND SUM(CASE WHEN a.kind = 'expense' THEN p.amount_minor ELSE 0 END) > 0
         ORDER BY e.payee_id, e.entry_date",
    )?;
    type Raw = (
        i64,
        String,
        String,
        i64,
        Option<i64>,
        Option<i64>,
        Option<String>,
    );
    let raw: Vec<Raw> = stmt
        .query_map([&since], |r| {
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
    let covered: BTreeSet<String> = list_schedules(conn, false)?
        .into_iter()
        .filter(|s| s.status != "cancelled")
        .map(|s| {
            crate::journal::normalize_payee(if s.payee.is_empty() {
                &s.name
            } else {
                &s.payee
            })
        })
        .collect();
    let mut by_payee: BTreeMap<i64, Vec<&Raw>> = BTreeMap::new();
    for r in &raw {
        by_payee.entry(r.0).or_default().push(r);
    }
    let mut out = vec![];
    for rows in by_payee.values() {
        let mut dates: Vec<(Date, &Raw)> = vec![];
        for r in rows {
            let d = parse_date(&r.2)?;
            if dates.last().is_none_or(|(p, _)| *p != d) {
                dates.push((d, r));
            }
        }
        if dates.len() < 3 {
            continue;
        }
        let gaps: Vec<i64> = dates
            .iter()
            .zip(dates.iter().skip(1))
            .map(|(a, b)| (b.0 - a.0).whole_days())
            .collect();
        let Some(freq) = classify_gap(&gaps) else {
            continue;
        };
        let Some(&(last_d, last)) = dates.last() else {
            continue;
        };
        if covered.contains(&crate::journal::normalize_payee(&last.1)) {
            continue;
        }
        let (Some(account_id), Some(category_id), Some(cur)) = (last.4, last.5, last.6.as_deref())
        else {
            continue;
        };
        let mut amounts: Vec<i64> = dates.iter().map(|(_, r)| r.3).collect();
        amounts.sort_unstable();
        let median = amounts.get(amounts.len() / 2).copied().unwrap_or(0);
        // integer heuristic: a spread above 10% of the median amount means the bill varies
        let spread = i128::from(
            amounts.last().copied().unwrap_or(0) - amounts.first().copied().unwrap_or(0),
        );
        let variable = spread * 10 > i128::from(median.max(1));
        let step = step_of(freq, 1, None)?;
        let next = nth(last_d, step, 1)?;
        out.push(Candidate {
            payee: last.1.clone(),
            frequency: freq.into(),
            occurrences: dates.len(),
            typical_amount: Money::new(Currency::new(cur)?, median),
            variable,
            last_date: fmt(last_d),
            next_due: fmt(next),
            account_id,
            category_id,
        });
    }
    out.sort_by_key(|c| c.payee.to_lowercase());
    Ok(out)
}
