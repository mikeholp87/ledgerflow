//! Savings goals. An allocation is a *virtual earmark* inside an account: the ledger is unchanged
//! (no money moves). The sum of earmarks on one account can never exceed that account's balance,
//! so the same money cannot count toward two goals.

use crate::accounts::get_account;
use crate::balances::account_balances;
use crate::dateutil::*;
use crate::error::{invalid, LedgerError, Result};
use crate::rates;
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize)]
pub struct Goal {
    pub id: i64,
    pub name: String,
    pub target: Money,
    pub deadline: Option<String>,
    pub priority: i64,
    pub status: String,
    pub monthly_contribution: Money,
    pub notes: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewGoal {
    pub name: String,
    pub target: Money,
    pub deadline: Option<String>,
    pub priority: i64,
    pub monthly_contribution: Option<Money>,
    pub notes: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GoalPatch {
    pub name: Option<String>,
    pub target: Option<Money>,
    /// empty string clears the deadline
    pub deadline: Option<String>,
    pub priority: Option<i64>,
    pub monthly_contribution: Option<Money>,
    pub notes: Option<String>,
    pub status: Option<String>,
}

const COLS: &str = "id, name, target_minor, currency, deadline, priority, status, monthly_contribution_minor, notes";

fn row_to_goal(r: &rusqlite::Row) -> rusqlite::Result<Goal> {
    let cur: String = r.get(3)?;
    let c = Currency::new(&cur).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            e.to_string().into(),
        )
    })?;
    Ok(Goal {
        id: r.get(0)?,
        name: r.get(1)?,
        target: Money::new(c, r.get(2)?),
        deadline: r.get(4)?,
        priority: r.get(5)?,
        status: r.get(6)?,
        monthly_contribution: Money::new(c, r.get(7)?),
        notes: r.get(8)?,
    })
}

pub fn get_goal(conn: &Connection, id: i64) -> Result<Goal> {
    conn.query_row(
        &format!("SELECT {COLS} FROM savings_goals WHERE id = ?1"),
        [id],
        row_to_goal,
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("goal #{id}")))
}

pub fn list_goals(conn: &Connection, include_archived: bool) -> Result<Vec<Goal>> {
    let sql = format!(
        "SELECT {COLS} FROM savings_goals {} ORDER BY priority, lower(name)",
        if include_archived {
            ""
        } else {
            "WHERE status <> 'archived'"
        }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], row_to_goal)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn check_goal(
    name: &str,
    target: Money,
    deadline: Option<&str>,
    priority: i64,
    contrib: Money,
) -> Result<Option<String>> {
    if name.trim().is_empty() || name.chars().count() > 120 {
        return invalid("goal name must be 1-120 characters");
    }
    if target.minor() <= 0 {
        return invalid("target must be greater than zero");
    }
    if !(1..=5).contains(&priority) {
        return invalid("priority must be 1 (highest) to 5");
    }
    if contrib.minor() < 0 || contrib.currency() != target.currency() {
        return invalid("monthly contribution must be non-negative and in the goal currency");
    }
    deadline
        .filter(|d| !d.is_empty())
        .map(check_date)
        .transpose()
}

pub fn create_goal(conn: &Connection, g: &NewGoal) -> Result<i64> {
    let contrib = g
        .monthly_contribution
        .unwrap_or(Money::zero(g.target.currency()));
    let deadline = check_goal(
        &g.name,
        g.target,
        g.deadline.as_deref(),
        g.priority,
        contrib,
    )?;
    conn.execute(
        "INSERT INTO savings_goals (uuid, name, target_minor, currency, deadline, priority, monthly_contribution_minor, notes, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![new_uuid(), g.name.trim(), g.target.minor(), g.target.currency().code(), deadline, g.priority, contrib.minor(), g.notes, now_rfc3339()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update_goal(conn: &Connection, id: i64, p: &GoalPatch) -> Result<()> {
    let g = get_goal(conn, id)?;
    let target = p.target.unwrap_or(g.target);
    if target.currency() != g.target.currency() {
        return invalid("a goal's currency cannot be changed");
    }
    let contrib = p.monthly_contribution.unwrap_or(g.monthly_contribution);
    let deadline_in = p.deadline.clone().or_else(|| g.deadline.clone());
    let name = p.name.clone().unwrap_or_else(|| g.name.clone());
    let priority = p.priority.unwrap_or(g.priority);
    let deadline = check_goal(&name, target, deadline_in.as_deref(), priority, contrib)?;
    let status = p.status.as_deref().unwrap_or(&g.status);
    if !["active", "achieved", "archived"].contains(&status) {
        return invalid("status must be active, achieved or archived");
    }
    conn.execute(
        "UPDATE savings_goals SET name=?2, target_minor=?3, deadline=?4, priority=?5, monthly_contribution_minor=?6, notes=?7, status=?8 WHERE id=?1",
        params![id, name.trim(), target.minor(), deadline, priority, contrib.minor(), p.notes.as_ref().unwrap_or(&g.notes), status],
    )?;
    Ok(())
}

/// Earmark `amount` of `account_id` for the goal (0 removes the earmark). The account's
/// total earmarks may not exceed its current ledger balance.
pub fn allocate(
    conn: &mut Connection,
    goal_id: i64,
    account_id: AccountId,
    amount: Money,
    date: &str,
    note: &str,
) -> Result<()> {
    get_goal(conn, goal_id)?;
    let acct = get_account(conn, account_id)?;
    if acct.kind != AccountKind::Asset || acct.currency != Some(amount.currency()) {
        return invalid("earmarks must be in an asset account, in that account's currency");
    }
    if amount.minor() < 0 {
        return invalid("earmark cannot be negative");
    }
    let date = check_date(date)?;
    let tx = conn.transaction()?;
    let old: i64 = tx
        .query_row(
            "SELECT amount_minor FROM goal_allocations WHERE goal_id=?1 AND account_id=?2",
            (goal_id, account_id),
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let others: i64 = tx.query_row("SELECT COALESCE(SUM(amount_minor),0) FROM goal_allocations WHERE account_id=?1 AND goal_id<>?2", (account_id, goal_id), |r| r.get(0))?;
    let balance = account_balances(&tx, None)?
        .into_iter()
        .find(|b| b.account_id == account_id)
        .map(|b| b.ledger.minor())
        .unwrap_or(0);
    if others + amount.minor() > balance {
        return invalid(format!(
            "only {} of \"{}\" is not already earmarked for other goals",
            Money::new(amount.currency(), (balance - others).max(0)),
            acct.name
        ));
    }
    if amount.minor() == 0 {
        tx.execute(
            "DELETE FROM goal_allocations WHERE goal_id=?1 AND account_id=?2",
            (goal_id, account_id),
        )?;
    } else {
        tx.execute(
            "INSERT INTO goal_allocations (goal_id, account_id, amount_minor) VALUES (?1,?2,?3) ON CONFLICT(goal_id, account_id) DO UPDATE SET amount_minor = excluded.amount_minor",
            (goal_id, account_id, amount.minor()),
        )?;
    }
    if amount.minor() != old {
        tx.execute(
            "INSERT INTO goal_events (goal_id, event_date, account_id, delta_minor, currency, note) VALUES (?1,?2,?3,?4,?5,?6)",
            params![goal_id, date, account_id, amount.minor() - old, amount.currency().code(), note],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct AllocationRow {
    pub account_id: AccountId,
    pub account_name: String,
    pub amount: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoalEvent {
    pub date: String,
    pub account_id: Option<AccountId>,
    pub delta: Money,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoalProgress {
    pub goal: Goal,
    pub allocated: Money,
    pub allocations: Vec<AllocationRow>,
    pub percent_funded: Decimal,
    pub remaining: Money,
    pub funded: bool,
    pub months_left: Option<i64>,
    pub overdue: bool,
    pub required_monthly: Option<Money>,
    pub estimated_completion: Option<String>,
    pub on_track: Option<bool>,
    pub shortfall_monthly: Option<Money>,
    pub over_allocated_accounts: Vec<String>,
    pub missing_rates: Vec<String>,
}

fn ceil_div(a: i64, b: i64) -> i64 {
    if b <= 0 {
        return 0;
    }
    a / b + i64::from(a % b != 0)
}

pub fn progress(conn: &Connection, goal_id: i64, today: &str) -> Result<GoalProgress> {
    let goal = get_goal(conn, goal_id)?;
    let today = check_date(today)?;
    let cur = goal.target.currency();
    let mut stmt = conn.prepare(
        "SELECT ga.account_id, a.name, ga.amount_minor, a.currency FROM goal_allocations ga JOIN accounts a ON a.id = ga.account_id WHERE ga.goal_id = ?1 ORDER BY a.name",
    )?;
    let raw: Vec<(i64, String, i64, String)> = stmt
        .query_map([goal_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let balances: BTreeMap<i64, i64> = account_balances(conn, None)?
        .into_iter()
        .map(|b| (b.account_id, b.ledger.minor()))
        .collect();
    let mut allocated = Money::zero(cur);
    let (mut allocations, mut missing, mut over) = (vec![], BTreeSet::new(), vec![]);
    for (aid, name, minor, ac) in raw {
        let m = Money::new(Currency::new(&ac)?, minor);
        match rates::convert(conn, m, cur, &today, RoundingPolicy::HalfEven)? {
            Some(v) => allocated = allocated.checked_add(v)?,
            None => {
                missing.insert(format!("{}->{}", m.currency(), cur));
            }
        }
        let total_on_account: i64 = conn.query_row(
            "SELECT COALESCE(SUM(amount_minor),0) FROM goal_allocations WHERE account_id = ?1",
            [aid],
            |r| r.get(0),
        )?;
        if total_on_account > balances.get(&aid).copied().unwrap_or(0) {
            over.push(name.clone());
        }
        allocations.push(AllocationRow {
            account_id: aid,
            account_name: name,
            amount: m,
        });
    }
    let target = goal.target.minor();
    let pct =
        (Decimal::from(allocated.minor()) * Decimal::from(100) / Decimal::from(target)).round_dp(1);
    let remaining = Money::new(cur, (target - allocated.minor()).max(0));
    let funded = remaining.is_zero();
    let (mut months_left, mut overdue, mut required, mut shortfall) = (None, false, None, None);
    if let Some(dl) = &goal.deadline {
        let days = (parse_date(dl)? - parse_date(&today)?).whole_days();
        if days <= 0 {
            overdue = !funded;
        } else {
            let m = i64::try_from(
                (Decimal::from(days) / Decimal::new(304_375, 4))
                    .round_dp_with_strategy(0, RoundingStrategy::AwayFromZero),
            )
            .unwrap_or(1)
            .max(1);
            months_left = Some(m);
            if !funded {
                let req = Money::new(cur, ceil_div(remaining.minor(), m));
                if goal.monthly_contribution.minor() > 0
                    && req.minor() > goal.monthly_contribution.minor()
                {
                    shortfall = Some(Money::new(
                        cur,
                        req.minor() - goal.monthly_contribution.minor(),
                    ));
                }
                required = Some(req);
            }
        }
    }
    let contrib = goal.monthly_contribution.minor();
    let estimated_completion = if funded {
        Some(today.clone())
    } else if contrib > 0 {
        Some(fmt(add_months_clamped(
            parse_date(&today)?,
            ceil_div(remaining.minor(), contrib),
        )?))
    } else {
        None
    };
    let on_track = match (&estimated_completion, &goal.deadline) {
        (Some(e), Some(d)) => Some(e <= d),
        _ => None,
    };
    Ok(GoalProgress {
        goal,
        allocated,
        allocations,
        percent_funded: pct,
        remaining,
        funded,
        months_left,
        overdue,
        required_monthly: required,
        estimated_completion,
        on_track,
        shortfall_monthly: shortfall,
        over_allocated_accounts: over,
        missing_rates: missing.into_iter().collect(),
    })
}

pub fn list_progress(conn: &Connection, today: &str) -> Result<Vec<GoalProgress>> {
    list_goals(conn, false)?
        .iter()
        .map(|g| progress(conn, g.id, today))
        .collect()
}

pub fn events(conn: &Connection, goal_id: i64) -> Result<Vec<GoalEvent>> {
    let mut stmt = conn.prepare("SELECT event_date, account_id, delta_minor, currency, note FROM goal_events WHERE goal_id = ?1 ORDER BY event_date DESC, id DESC")?;
    let raw: Vec<(String, Option<i64>, i64, String, String)> = stmt
        .query_map([goal_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(date, account_id, d, c, note)| {
            Ok(GoalEvent {
                date,
                account_id,
                delta: Money::new(Currency::new(&c)?, d),
                note,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectionPoint {
    pub month: u32,
    pub balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Projection {
    pub points: Vec<ProjectionPoint>,
    pub months_to_target: Option<u32>,
}

/// What-if: start from `current`, add `monthly` each month, optionally growing at `annual_rate_pct`
/// (compounded monthly, rounded half-even to the minor unit each month). Illustrative only.
pub fn project(
    target: Money,
    current: Money,
    monthly: Money,
    annual_rate_pct: Decimal,
    months: u32,
) -> Result<Projection> {
    if [target.currency(), monthly.currency()]
        .iter()
        .any(|c| *c != current.currency())
        || monthly.minor() < 0
    {
        return invalid("amounts must share a currency and the contribution cannot be negative");
    }
    if annual_rate_pct < Decimal::ZERO || annual_rate_pct > Decimal::from(100) {
        return invalid("rate must be between 0 and 100 percent");
    }
    let monthly_rate = annual_rate_pct / Decimal::from(1200);
    let (mut bal, mut points, mut reached) = (
        current,
        vec![ProjectionPoint {
            month: 0,
            balance: current,
        }],
        None,
    );
    if bal.minor() >= target.minor() {
        reached = Some(0);
    }
    for m in 1..=months.clamp(1, 600) {
        let growth = bal.checked_mul_decimal(monthly_rate, RoundingPolicy::HalfEven)?;
        bal = bal.checked_add(growth)?.checked_add(monthly)?;
        points.push(ProjectionPoint {
            month: m,
            balance: bal,
        });
        if reached.is_none() && bal.minor() >= target.minor() {
            reached = Some(m);
        }
    }
    Ok(Projection {
        points,
        months_to_target: reached,
    })
}
