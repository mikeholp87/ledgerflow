//! Cash-flow forecast: day-by-day projected balance of your cash accounts.
//!
//! This is a *projection from stated assumptions*, not a prediction. It starts from
//! the ledger balance of the selected cash accounts today and adds, in this order:
//!   1. transactions already recorded with a future date,
//!   2. overdue unpaid bills (placed on the first forecast day),
//!   3. active recurring schedules (income, bills, transfers) on their due dates,
//!      skipping dates that are already posted or skipped, using the latest price change,
//!   4. loan payments from saved loan terms (unless a scheduled transfer already pays that loan),
//!   5. one-off items you add,
//!   6. a baseline of everyday spending: the average of the last months' spending from these
//!      accounts, excluding bills that came from schedules and categories a schedule already covers
//!      (or a fixed monthly amount you choose).
//!
//! Credit-card spending enters only through card payments you schedule. Income that is not
//! scheduled is not assumed. Everything is integer minor units in one currency.

use crate::accounts::get_account;
use crate::dateutil::{add_days, fmt, month_range, ym_add};
use crate::error::{invalid, LedgerError, Result};
use crate::loans;
use crate::recurring::{due_dates, list_schedules, price_on, step_of};
use crate::types::*;
use finance_core::{Currency, Money};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const MAX_HORIZON_DAYS: u32 = 730;

#[derive(Debug, Clone, Deserialize)]
pub struct OneOff {
    pub date: String,
    pub label: String,
    /// Signed: positive = money in, negative = money out.
    pub amount: Money,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Baseline {
    /// No allowance for unscheduled spending.
    None,
    /// Average of the last `lookback_months` complete calendar months.
    Average { lookback_months: u32 },
    /// A fixed amount per month.
    Fixed { monthly: Money },
}

#[derive(Debug, Clone, Deserialize)]
pub struct ForecastRequest {
    /// The UI's local date; day 0 of the forecast.
    pub today: String,
    pub horizon_days: u32,
    pub currency: Currency,
    /// Cash accounts to include; empty = every open cash account in `currency`.
    #[serde(default)]
    pub accounts: Vec<AccountId>,
    pub baseline: Baseline,
    /// Flag the first day the balance drops below this (default zero).
    pub minimum_balance: Option<Money>,
    #[serde(default)]
    pub one_offs: Vec<OneOff>,
    #[serde(default = "yes")]
    pub include_loans: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub date: String,
    pub label: String,
    /// Signed change to cash.
    pub amount: Money,
    /// recorded | overdue | schedule | loan | one_off
    pub source: String,
    pub estimated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Day {
    pub date: String,
    pub balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonthRollup {
    pub month: String,
    pub inflow: Money,
    pub outflow: Money,
    pub ending_balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mark {
    pub date: String,
    pub balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Forecast {
    pub currency: Currency,
    pub start_date: String,
    pub end_date: String,
    pub accounts: Vec<AccountId>,
    pub starting_balance: Money,
    pub ending_balance: Money,
    pub total_in: Money,
    pub total_out: Money,
    /// Total baseline spending allowance over the horizon (included in the ending balance).
    pub baseline_total: Money,
    /// The monthly figure behind the baseline (0 when none).
    pub baseline_monthly: Money,
    pub days: Vec<Day>,
    pub events: Vec<Event>,
    pub months: Vec<MonthRollup>,
    pub lowest: Mark,
    pub first_below_minimum: Option<Mark>,
    pub warnings: Vec<String>,
    pub assumptions: Vec<String>,
}

fn overflow() -> LedgerError {
    LedgerError::Validation("amount out of range".into())
}

fn cash_accounts(conn: &Connection, r: &ForecastRequest) -> Result<Vec<AccountId>> {
    if r.accounts.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT id FROM accounts WHERE kind = 'asset' AND is_archived = 0 AND currency = ?1
               AND subtype IN ('checking','savings','cash','e_wallet','wise','paypal') ORDER BY id",
        )?;
        let ids: Vec<AccountId> = stmt
            .query_map([r.currency.code()], |x| x.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        return Ok(ids);
    }
    for id in &r.accounts {
        let a = get_account(conn, *id)?;
        if a.kind != AccountKind::Asset
            || !CASH_SUBTYPES.contains(&a.subtype.as_str())
            || a.currency != Some(r.currency)
        {
            return invalid(format!(
                "\"{}\" is not an open cash account in {}",
                a.name, r.currency
            ));
        }
    }
    Ok(r.accounts.clone())
}

pub fn forecast(conn: &Connection, r: &ForecastRequest) -> Result<Forecast> {
    if r.horizon_days == 0 || r.horizon_days > MAX_HORIZON_DAYS {
        return invalid(format!("horizon must be 1-{MAX_HORIZON_DAYS} days"));
    }
    let today = check_date(&r.today)?;
    let start = parse_date(&today)?;
    let end = fmt(add_days(start, i64::from(r.horizon_days))?);
    let cur = r.currency;
    let accts = cash_accounts(conn, r)?;
    let set: HashSet<AccountId> = accts.iter().copied().collect();
    let mut warnings: Vec<String> = vec![];
    let mut assumptions: Vec<String> = vec![];
    if accts.is_empty() {
        return invalid(format!("no open cash account in {cur} to forecast"));
    }
    let id_list = accts
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");

    // starting balance (ledger as of today)
    let starting: i64 = conn.query_row(
        &format!("SELECT COALESCE(SUM(amount_minor),0) FROM postings WHERE account_id IN ({id_list}) AND entry_date <= ?1"),
        [&today],
        |x| x.get(0),
    )?;

    let mut events: Vec<Event> = vec![];
    let money = |m: i64| Money::new(cur, m);
    let first_day = fmt(add_days(start, 1)?);

    // 1. recorded future-dated entries
    {
        let mut stmt = conn.prepare(&format!(
            "SELECT e.entry_date, COALESCE(py.name, NULLIF(e.memo,''), e.kind), SUM(p.amount_minor)
             FROM postings p JOIN journal_entries e ON e.id = p.entry_id LEFT JOIN payees py ON py.id = e.payee_id
             WHERE p.account_id IN ({id_list}) AND e.entry_date > ?1 AND e.entry_date <= ?2 AND e.voided_by_entry_id IS NULL
             GROUP BY e.id ORDER BY e.entry_date, e.id"
        ))?;
        let rows: Vec<(String, String, i64)> = stmt
            .query_map([&today, &end], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (date, label, amt) in rows {
            if amt != 0 {
                events.push(Event {
                    date,
                    label,
                    amount: money(amt),
                    source: "recorded".into(),
                    estimated: false,
                });
            }
        }
    }

    // 2. overdue unpaid bills
    {
        let mut stmt = conn.prepare(
            "SELECT s.name, s.kind, s.account_id, s.to_account_id, s.currency, o.amount_minor
             FROM scheduled_occurrences o JOIN recurring_schedules s ON s.id = o.schedule_id
             WHERE o.status = 'pending' AND o.due_date <= ?1 AND s.status = 'active'",
        )?;
        let rows: Vec<(String, String, i64, Option<i64>, String, i64)> = stmt
            .query_map([&today], |x| {
                Ok((
                    x.get(0)?,
                    x.get(1)?,
                    x.get(2)?,
                    x.get(3)?,
                    x.get(4)?,
                    x.get(5)?,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        for (name, kind, from, to, c, amt) in rows {
            if c != cur.code() {
                continue;
            }
            let net = net_effect(&kind, from, to, amt, &set);
            if net != 0 {
                events.push(Event {
                    date: first_day.clone(),
                    label: format!("{name} (overdue)"),
                    amount: money(net),
                    source: "overdue".into(),
                    estimated: false,
                });
            }
        }
    }

    // 3. recurring schedules
    let schedules = list_schedules(conn, false)?;
    let done: HashSet<(i64, String)> = {
        let mut stmt = conn.prepare("SELECT schedule_id, due_date FROM scheduled_occurrences WHERE status IN ('posted','skipped')")?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |x| Ok((x.get(0)?, x.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        rows.into_iter().collect()
    };
    let mut other_currency = 0;
    let mut covered_categories: HashSet<AccountId> = HashSet::new();
    let mut loan_accounts_paid_by_schedule: HashSet<AccountId> = HashSet::new();
    for s in schedules.iter().filter(|s| s.status == "active") {
        if s.amount.currency() != cur {
            other_currency += 1;
            continue;
        }
        if s.kind == "expense" {
            if let Some(c) = s.category_id {
                covered_categories.insert(c);
            }
        }
        if let (Some(to), "transfer") = (s.to_account_id, s.kind.as_str()) {
            loan_accounts_paid_by_schedule.insert(to);
        }
        let step = step_of(&s.frequency, s.every_n, s.custom_unit.as_deref())?;
        let anchor = parse_date(&s.anchor_date)?;
        let endd = s.end_date.as_deref().map(parse_date).transpose()?;
        for d in due_dates(anchor, step, endd, add_days(start, 1)?, parse_date(&end)?)? {
            let ds = fmt(d);
            if done.contains(&(s.id, ds.clone())) {
                continue;
            }
            let amt = price_on(conn, s, &ds)?;
            let net = net_effect(&s.kind, s.account_id, s.to_account_id, amt, &set);
            if net != 0 {
                events.push(Event {
                    date: ds,
                    label: s.name.clone(),
                    amount: money(net),
                    source: "schedule".into(),
                    estimated: s.variable,
                });
            }
        }
    }
    if other_currency > 0 {
        warnings.push(format!(
            "{other_currency} recurring schedule(s) in another currency were left out"
        ));
    }

    // 4. loan payments from saved terms
    if r.include_loans {
        let mut stmt = conn.prepare("SELECT account_id FROM loan_terms ORDER BY account_id")?;
        let loan_ids: Vec<AccountId> = stmt
            .query_map([], |x| x.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        for id in loan_ids {
            let a = get_account(conn, id)?;
            if a.currency != Some(cur) || loan_accounts_paid_by_schedule.contains(&id) {
                continue;
            }
            let p = match loans::project(conn, id, &today, None) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let plan = p.with_extra.as_ref().unwrap_or(&p.baseline);
            for row in &plan.rows {
                if row.date.as_str() > today.as_str() && row.date.as_str() <= end.as_str() {
                    let out = row
                        .payment
                        .minor()
                        .checked_add(row.extra.minor())
                        .ok_or_else(overflow)?;
                    events.push(Event {
                        date: row.date.clone(),
                        label: format!("Loan payment: {}", a.name),
                        amount: money(-out),
                        source: "loan".into(),
                        estimated: true,
                    });
                }
            }
        }
    }

    // 5. one-offs
    for o in &r.one_offs {
        let d = check_date(&o.date)?;
        if o.amount.currency() != cur {
            return invalid(format!("one-off items must be in {cur}"));
        }
        if o.amount.minor() == 0 || o.label.trim().is_empty() || o.label.chars().count() > 120 {
            return invalid("each one-off item needs a label and a non-zero amount");
        }
        if d.as_str() <= today.as_str() || d.as_str() > end.as_str() {
            return invalid("one-off items must fall inside the forecast period");
        }
        events.push(Event {
            date: d,
            label: o.label.trim().to_string(),
            amount: o.amount,
            source: "one_off".into(),
            estimated: false,
        });
    }

    // 6. baseline spending as a per-day rate num/den (exact integer arithmetic)
    let (num, den, baseline_monthly): (i128, i128, i64) = match &r.baseline {
        Baseline::None => (0, 1, 0),
        Baseline::Fixed { monthly } => {
            if monthly.currency() != cur || monthly.minor() < 0 {
                return invalid(
                    "the fixed monthly amount must be in the forecast currency and not negative",
                );
            }
            (i128::from(monthly.minor()) * 12, 365, monthly.minor())
        }
        Baseline::Average { lookback_months } => {
            let m = i64::from((*lookback_months).clamp(1, 12));
            let cur_ym = today.get(..7).unwrap_or_default().to_string();
            let from_ym = ym_add(&cur_ym, -m)?;
            let prev_ym = ym_add(&cur_ym, -1)?;
            let (from, _) = month_range(&from_ym)?;
            let (_, to) = month_range(&prev_ym)?;
            let covered = if covered_categories.is_empty() {
                "0".to_string()
            } else {
                covered_categories
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let total: i64 = conn.query_row(
                &format!(
                    "SELECT COALESCE(SUM(x.amount_minor), 0) FROM postings x
                       JOIN accounts a ON a.id = x.account_id
                       JOIN journal_entries e ON e.id = x.entry_id
                     WHERE a.kind = 'expense' AND x.currency = ?3 AND e.entry_date BETWEEN ?1 AND ?2
                       AND x.account_id NOT IN ({covered})
                       AND NOT EXISTS (SELECT 1 FROM scheduled_occurrences o WHERE o.entry_id = e.id)
                       AND EXISTS (SELECT 1 FROM postings c WHERE c.entry_id = e.id AND c.account_id IN ({id_list}))"
                ),
                params![from, to, cur.code()],
                |x| x.get(0),
            )?;
            let days = (parse_date(&to)? - parse_date(&from)?).whole_days() + 1;
            if total == 0 {
                warnings.push("no everyday spending history in the lookback window, so no baseline spending is assumed".into());
            }
            let monthly =
                i64::try_from(i128::from(total) / i128::from(m)).map_err(|_| overflow())?;
            (i128::from(total), i128::from(days.max(1)), monthly)
        }
    };

    // assemble the day-by-day series
    let h = i64::from(r.horizon_days);
    let mut by_day: BTreeMap<String, i64> = BTreeMap::new();
    for e in &events {
        let slot = by_day.entry(e.date.clone()).or_default();
        *slot = slot.checked_add(e.amount.minor()).ok_or_else(overflow)?;
    }
    let minimum = r.minimum_balance.map_or(0, |m| m.minor());
    let mut bal = starting;
    let mut days = vec![Day {
        date: today.clone(),
        balance: money(bal),
    }];
    let mut lowest = Mark {
        date: today.clone(),
        balance: money(bal),
    };
    let mut below: Option<Mark> = (bal < minimum).then(|| Mark {
        date: today.clone(),
        balance: money(bal),
    });
    let (mut total_in, mut total_out, mut base_total) = (0i64, 0i64, 0i64);
    let mut months: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for k in 1..=h {
        let date = fmt(add_days(start, k)?);
        // exact: cumulative floor(num*k/den) - floor(num*(k-1)/den)
        let spend = i64::try_from(num * i128::from(k) / den - num * i128::from(k - 1) / den)
            .map_err(|_| overflow())?;
        base_total += spend;
        let change = by_day.get(&date).copied().unwrap_or(0);
        bal = bal
            .checked_sub(spend)
            .and_then(|b| b.checked_add(change))
            .ok_or_else(overflow)?;
        let mo = months
            .entry(date.get(..7).unwrap_or_default().to_string())
            .or_default();
        if change > 0 {
            total_in += change;
            mo.0 += change;
        } else {
            total_out -= change;
            mo.1 -= change;
        }
        total_out += spend;
        mo.1 += spend;
        if bal < lowest.balance.minor() {
            lowest = Mark {
                date: date.clone(),
                balance: money(bal),
            };
        }
        if below.is_none() && bal < minimum {
            below = Some(Mark {
                date: date.clone(),
                balance: money(bal),
            });
        }
        days.push(Day {
            date,
            balance: money(bal),
        });
    }
    // month rollups with ending balances
    let mut rollups = vec![];
    for (ym, (inflow, outflow)) in &months {
        let ending = days
            .iter()
            .rev()
            .find(|d| d.date.starts_with(ym.as_str()))
            .map_or(0, |d| d.balance.minor());
        rollups.push(MonthRollup {
            month: ym.clone(),
            inflow: money(*inflow),
            outflow: money(*outflow),
            ending_balance: money(ending),
        });
    }
    events.sort_by(|a, b| a.date.cmp(&b.date).then(a.label.cmp(&b.label)));

    if schedules.iter().filter(|s| s.status == "active").count() == 0 && events.is_empty() {
        warnings.push("no recurring schedules or future transactions exist, so the forecast only reflects the baseline".into());
    }
    assumptions.push("Starts from today's ledger balance of the selected cash accounts.".into());
    assumptions.push("Recurring schedules repeat on their due dates; variable bills use their saved amount. Dates already posted or skipped are not repeated.".into());
    assumptions.push("Income is only counted when it is scheduled. Credit-card spending is counted when you schedule the card payment.".into());
    assumptions.push(match &r.baseline {
        Baseline::None => "No allowance for everyday unscheduled spending.".into(),
        Baseline::Fixed { .. } => "Everyday spending is a fixed monthly amount, spread evenly across days.".into(),
        Baseline::Average { lookback_months } => format!("Everyday spending is the average of the last {lookback_months} complete month(s) from these accounts, leaving out bills that came from schedules and categories a schedule already covers, spread evenly across days."),
    });
    assumptions.push("Amounts are not adjusted for inflation or interest earned.".into());

    Ok(Forecast {
        currency: cur,
        start_date: today,
        end_date: end,
        accounts: accts,
        starting_balance: money(starting),
        ending_balance: money(bal),
        total_in: money(total_in),
        total_out: money(total_out),
        baseline_total: money(base_total),
        baseline_monthly: money(baseline_monthly),
        days,
        events,
        months: rollups,
        lowest,
        first_below_minimum: below,
        warnings,
        assumptions,
    })
}

/// Net change to the selected cash accounts from one occurrence of a schedule.
fn net_effect(
    kind: &str,
    from: AccountId,
    to: Option<AccountId>,
    amt: i64,
    set: &HashSet<AccountId>,
) -> i64 {
    match kind {
        "income" => {
            if set.contains(&from) {
                amt
            } else {
                0
            }
        }
        "expense" => {
            if set.contains(&from) {
                -amt
            } else {
                0
            }
        }
        "transfer" => {
            let out = if set.contains(&from) { amt } else { 0 };
            let inn = if to.is_some_and(|t| set.contains(&t)) {
                amt
            } else {
                0
            };
            inn - out
        }
        _ => 0,
    }
}
