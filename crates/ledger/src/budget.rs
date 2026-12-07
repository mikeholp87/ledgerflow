//! Budgeting engine. Budgets are planning records: allocations never create ledger rows.
//! Switching a budget's method only changes how the same stored data is interpreted;
//! the ledger is untouched.
//!
//! Conventions
//! * Everything is valued in the budget's currency, using the rate in effect at the end of the
//!   month (or period) the amount belongs to. Missing rates are reported, never guessed.
//! * Expense actuals = debit − credit on the category; income actuals = −(debit − credit).
//! * Rollover (monthly budgets): `none` | `unused` (carry only positive leftovers) | `all`
//!   (carry overspending too). Envelope budgets always carry everything.
//! * Envelope: unassigned = budgetable cash − Σ envelope balances. Budgetable cash = on-budget
//!   cash-like asset accounts (checking, savings, cash, wallets) minus on-budget credit-card debt.
//!   Card spending reduces its envelope immediately; the later card payment is a transfer and
//!   changes neither side, so unassigned stays consistent.

use crate::accounts::get_account;
use crate::balances::account_balances;
use crate::dateutil::*;
use crate::error::{invalid, LedgerError, Result};
use crate::rates;
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const POLICY: RoundingPolicy = RoundingPolicy::HalfEven;
pub const METHODS: &[&str] = &[
    "category",
    "zero_based",
    "envelope",
    "percentage",
    "fifty_thirty_twenty",
    "custom",
];
pub const SCOPES: &[&str] = &["all", "personal", "business"];
pub const PERIOD_KINDS: &[&str] = &["monthly", "annual", "custom"];
pub const ROLLOVERS: &[&str] = &["none", "unused", "all"];

#[derive(Debug, Clone, Serialize)]
pub struct Budget {
    pub id: i64,
    pub name: String,
    pub method: String,
    pub scope: String,
    pub period_kind: String,
    pub custom_start: Option<String>,
    pub custom_end: Option<String>,
    pub currency: Currency,
    pub rollover_mode: String,
    pub start_period: String,
    pub is_archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewBudget {
    pub name: String,
    pub method: String,
    pub scope: String,
    pub period_kind: String,
    pub custom_start: Option<String>,
    pub custom_end: Option<String>,
    pub currency: Currency,
    pub rollover_mode: String,
    pub start_period: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BudgetPatch {
    pub name: Option<String>,
    pub method: Option<String>,
    pub scope: Option<String>,
    pub rollover_mode: Option<String>,
    pub is_archived: Option<bool>,
}

fn one_of(v: &str, list: &[&str], what: &str) -> Result<()> {
    if list.contains(&v) {
        Ok(())
    } else {
        invalid(format!("unknown {what} {v:?}"))
    }
}

pub fn create_budget(conn: &Connection, b: &NewBudget) -> Result<i64> {
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("budget name must be 1-120 characters");
    }
    one_of(&b.method, METHODS, "method")?;
    one_of(&b.scope, SCOPES, "scope")?;
    one_of(&b.period_kind, PERIOD_KINDS, "period kind")?;
    one_of(&b.rollover_mode, ROLLOVERS, "rollover mode")?;
    parse_ym(&b.start_period)?;
    let (cs, ce) = if b.period_kind == "custom" {
        let (s, e) = (
            b.custom_start.as_deref().map(check_date).transpose()?,
            b.custom_end.as_deref().map(check_date).transpose()?,
        );
        match (&s, &e) {
            (Some(s), Some(e)) if s <= e => {}
            _ => return invalid("a custom budget needs a start date on or before its end date"),
        }
        (s, e)
    } else {
        (None, None)
    };
    conn.execute(
        "INSERT INTO budgets (uuid, name, method, scope, period_kind, custom_start, custom_end, currency, rollover_mode, start_period, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![new_uuid(), name, b.method, b.scope, b.period_kind, cs, ce, b.currency.code(), b.rollover_mode, b.start_period, now_rfc3339()],
    )
    .map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => LedgerError::Validation("a budget with that name already exists".into()),
        e => e.into(),
    })?;
    Ok(conn.last_insert_rowid())
}

fn row_to_budget(r: &rusqlite::Row) -> rusqlite::Result<Budget> {
    let cur: String = r.get(7)?;
    Ok(Budget {
        id: r.get(0)?,
        name: r.get(1)?,
        method: r.get(2)?,
        scope: r.get(3)?,
        period_kind: r.get(4)?,
        custom_start: r.get(5)?,
        custom_end: r.get(6)?,
        currency: Currency::new(&cur).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                e.to_string().into(),
            )
        })?,
        rollover_mode: r.get(8)?,
        start_period: r.get(9)?,
        is_archived: r.get::<_, i64>(10)? != 0,
    })
}
const BUDGET_COLS: &str = "id, name, method, scope, period_kind, custom_start, custom_end, currency, rollover_mode, start_period, is_archived";

pub fn get_budget(conn: &Connection, id: i64) -> Result<Budget> {
    conn.query_row(
        &format!("SELECT {BUDGET_COLS} FROM budgets WHERE id = ?1"),
        [id],
        row_to_budget,
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("budget #{id}")))
}

pub fn list_budgets(conn: &Connection, include_archived: bool) -> Result<Vec<Budget>> {
    let sql = format!(
        "SELECT {BUDGET_COLS} FROM budgets {} ORDER BY lower(name)",
        if include_archived {
            ""
        } else {
            "WHERE is_archived = 0"
        }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], row_to_budget)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Changing the method/scope/rollover re-interprets stored data; ledger rows are never touched.
pub fn update_budget(conn: &Connection, id: i64, p: &BudgetPatch) -> Result<()> {
    let b = get_budget(conn, id)?;
    let (method, scope, roll) = (
        p.method.as_deref().unwrap_or(&b.method),
        p.scope.as_deref().unwrap_or(&b.scope),
        p.rollover_mode.as_deref().unwrap_or(&b.rollover_mode),
    );
    one_of(method, METHODS, "method")?;
    one_of(scope, SCOPES, "scope")?;
    one_of(roll, ROLLOVERS, "rollover mode")?;
    let name = p.name.as_deref().map(str::trim).unwrap_or(&b.name);
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("budget name must be 1-120 characters");
    }
    conn.execute(
        "UPDATE budgets SET name=?2, method=?3, scope=?4, rollover_mode=?5, is_archived=?6 WHERE id=?1",
        params![id, name, method, scope, roll, i64::from(p.is_archived.unwrap_or(b.is_archived))],
    )?;
    Ok(())
}

pub fn set_bucket(conn: &Connection, category_id: AccountId, bucket: Option<&str>) -> Result<()> {
    let c = get_account(conn, category_id)?;
    if c.kind != AccountKind::Expense {
        return invalid("only expense categories can be placed in a 50/30/20 bucket");
    }
    match bucket {
        None => conn.execute(
            "DELETE FROM category_buckets WHERE category_id = ?1",
            [category_id],
        )?,
        Some(b) => {
            one_of(b, &["needs", "wants", "savings"], "bucket")?;
            conn.execute(
                "INSERT INTO category_buckets (category_id, bucket) VALUES (?1, ?2) ON CONFLICT(category_id) DO UPDATE SET bucket = excluded.bucket",
                (category_id, b),
            )?
        }
    };
    Ok(())
}

pub fn list_buckets(conn: &Connection) -> Result<BTreeMap<AccountId, String>> {
    let mut stmt = conn.prepare("SELECT category_id, bucket FROM category_buckets")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<BTreeMap<_, _>, _>>()?;
    Ok(rows)
}

// ---------------------------------------------------------------- periods

fn period_bounds(b: &Budget, key: &str) -> Result<(String, String)> {
    match b.period_kind.as_str() {
        "monthly" => month_range(key),
        "annual" => {
            if key.len() != 4 || key.parse::<u16>().is_err() {
                return invalid(format!("invalid year {key:?}"));
            }
            Ok((format!("{key}-01-01"), format!("{key}-12-31")))
        }
        _ => {
            if key != "custom" {
                return invalid("a custom budget has a single period named 'custom'");
            }
            match (&b.custom_start, &b.custom_end) {
                (Some(s), Some(e)) => Ok((s.clone(), e.clone())),
                _ => invalid("custom budget has no dates"),
            }
        }
    }
}

// ---------------------------------------------------------------- conversion

pub(crate) struct Conv<'a> {
    conn: &'a Connection,
    to: Currency,
    cache: HashMap<(String, String), Option<Decimal>>,
    pub(crate) missing: BTreeSet<String>,
}
impl<'a> Conv<'a> {
    pub(crate) fn new(conn: &'a Connection, to: Currency) -> Self {
        Self {
            conn,
            to,
            cache: HashMap::new(),
            missing: BTreeSet::new(),
        }
    }
    /// Convert `minor` of `cur` valued at `date`; None (and a recorded warning) when no rate exists.
    pub(crate) fn minor(&mut self, minor: i64, cur: Currency, date: &str) -> Result<Option<i64>> {
        if cur == self.to {
            return Ok(Some(minor));
        }
        let key = (cur.code().to_string(), date.to_string());
        let rate = match self.cache.get(&key) {
            Some(r) => *r,
            None => {
                let r = rates::rate_on(self.conn, cur, self.to, date)?.map(|i| i.rate);
                self.cache.insert(key, r);
                r
            }
        };
        match rate {
            Some(r) => Ok(Some(
                Money::new(cur, minor).convert(self.to, r, POLICY)?.minor(),
            )),
            None => {
                self.missing.insert(format!("{}->{}", cur, self.to));
                Ok(None)
            }
        }
    }
}

struct CatMeta {
    name: String,
    kind: AccountKind,
    parent_id: Option<i64>,
    archived: bool,
    in_budget: bool,
}

fn category_meta(conn: &Connection) -> Result<BTreeMap<AccountId, CatMeta>> {
    let mut stmt = conn.prepare("SELECT id, name, kind, parent_id, is_archived, include_in_budget FROM accounts WHERE kind IN ('income','expense')")?;
    let rows: Vec<(i64, String, String, Option<i64>, i64, i64)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    rows.into_iter()
        .map(|(id, name, kind, parent_id, a, ib)| {
            Ok((
                id,
                CatMeta {
                    name,
                    kind: AccountKind::parse(&kind)?,
                    parent_id,
                    archived: a != 0,
                    in_budget: ib != 0,
                },
            ))
        })
        .collect()
}

/// Natural-sign actuals per (category, month-or-"") in the budget currency.
/// `by_month` groups by `YYYY-MM` and values each month at its own month-end rate.
fn actuals(
    conn: &Connection,
    conv: &mut Conv,
    b: &Budget,
    meta: &BTreeMap<AccountId, CatMeta>,
    from: &str,
    to: &str,
    by_month: bool,
) -> Result<BTreeMap<(AccountId, String), i64>> {
    let join = if b.scope == "all" {
        ""
    } else {
        "JOIN journal_entries e ON e.id = p.entry_id"
    };
    let filt = if b.scope == "all" {
        String::new()
    } else {
        format!("AND e.classification = '{}'", b.scope)
    }; // scope validated against SCOPES
    let grp = if by_month {
        "substr(p.entry_date, 1, 7)"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT p.account_id, {grp}, p.currency, SUM(p.amount_minor) FROM postings p {join}
         WHERE p.entry_date BETWEEN ?1 AND ?2 {filt} GROUP BY 1, 2, 3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows: Vec<(i64, String, String, i64)> = stmt
        .query_map([from, to], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out: BTreeMap<(AccountId, String), i64> = BTreeMap::new();
    for (acct, m, cur, sum) in rows {
        let Some(c) = meta.get(&acct) else { continue };
        if !c.in_budget {
            continue;
        }
        let natural = if c.kind == AccountKind::Income {
            -sum
        } else {
            sum
        };
        let date = if by_month {
            month_range(&m)?.1
        } else {
            to.to_string()
        };
        if let Some(v) = conv.minor(natural, Currency::new(&cur)?, &date)? {
            *out.entry((acct, m)).or_default() += v;
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, Default)]
struct Alloc {
    planned: i64,
    percent: Option<Decimal>,
}

fn allocations(
    conn: &Connection,
    budget_id: i64,
    key_from: &str,
    key_to: &str,
) -> Result<BTreeMap<(AccountId, String), Alloc>> {
    let mut stmt = conn.prepare("SELECT category_id, period_key, planned_minor, percent FROM budget_allocations WHERE budget_id = ?1 AND period_key BETWEEN ?2 AND ?3")?;
    let rows: Vec<(i64, String, i64, Option<String>)> = stmt
        .query_map(params![budget_id, key_from, key_to], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .map(|(c, k, planned, pct)| {
            (
                (c, k),
                Alloc {
                    planned,
                    percent: pct.and_then(|p| p.parse().ok()),
                },
            )
        })
        .collect())
}

fn pct_of(base: i64, pct: Decimal) -> i64 {
    i64::try_from(
        (Decimal::from(base) * pct / Decimal::from(100))
            .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointNearestEven),
    )
    .unwrap_or(0)
}

/// Planned amount for a category in a month under the budget's method.
fn effective_planned(method: &str, a: Alloc, base_income: i64) -> i64 {
    if method == "percentage" {
        if let Some(p) = a.percent {
            return pct_of(base_income, p);
        }
    }
    a.planned
}

// ---------------------------------------------------------------- planner output

#[derive(Debug, Clone, Serialize)]
pub struct PlannerRow {
    pub category_id: AccountId,
    pub name: String,
    pub kind: AccountKind,
    pub parent_id: Option<AccountId>,
    pub planned: Money,
    pub actual: Money,
    pub carried_in: Money,
    /// expense: carried_in + planned − actual; income: planned − actual (still to receive)
    pub remaining: Money,
    pub forecast: Money,
    pub pct_used: Option<Decimal>,
    /// ok | warning | over | unbudgeted
    pub status: String,
    pub prior_year_actual: Option<Money>,
    pub percent: Option<Decimal>,
    pub bucket: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Totals {
    pub planned_income: Money,
    pub actual_income: Money,
    pub planned_expenses: Money,
    pub actual_expenses: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZeroBased {
    pub planned_income: Money,
    pub planned_expenses: Money,
    /// planned income − planned expenses; zero means every unit of income has a job
    pub unallocated: Money,
    pub balanced: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvelopeSummary {
    pub budgetable_cash: Money,
    pub assigned_total: Money,
    pub unassigned: Money,
    pub overspent_envelopes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct BucketRow {
    pub bucket: String,
    pub target_pct: i64,
    pub target: Money,
    pub actual: Money,
    pub actual_pct: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Planner {
    pub budget: Budget,
    pub period_key: String,
    pub from: String,
    pub to: String,
    pub rows: Vec<PlannerRow>,
    pub totals: Totals,
    pub base_income: Money,
    pub zero_based: Option<ZeroBased>,
    pub envelope: Option<EnvelopeSummary>,
    pub buckets: Option<Vec<BucketRow>>,
    pub unbucketed_spending: Option<Money>,
    pub missing_rates: Vec<String>,
}

/// On-budget cash minus on-budget credit-card debt, valued in `cur` at `as_of`.
fn budgetable_cash(conn: &Connection, conv: &mut Conv, as_of: &str) -> Result<i64> {
    let mut stmt = conn.prepare("SELECT id FROM accounts WHERE include_in_budget = 1 AND is_archived = 0 OR (include_in_budget = 1)")?;
    let ok: BTreeSet<i64> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let mut total = 0i64;
    for b in account_balances(conn, Some(as_of))? {
        let counts = ok.contains(&b.account_id)
            && ((b.kind == AccountKind::Asset && CASH_SUBTYPES.contains(&b.subtype.as_str()))
                || (b.kind == AccountKind::Liability && b.subtype == "credit_card"));
        if counts {
            // liability ledger is negative (credit), so adding it subtracts the debt
            if let Some(v) = conv.minor(b.ledger.minor(), b.currency, as_of)? {
                total += v;
            }
        }
    }
    Ok(total)
}

fn prior_month(key: &str) -> Result<String> {
    ym_add(key, -1)
}

pub fn planner(
    conn: &Connection,
    budget_id: i64,
    period_key: &str,
    today: &str,
) -> Result<Planner> {
    let b = get_budget(conn, budget_id)?;
    let today = check_date(today)?;
    let (from, to) = period_bounds(&b, period_key)?;
    let cur = b.currency;
    let meta = category_meta(conn)?;
    let mut conv = Conv::new(conn, cur);
    let z = |m: i64| Money::new(cur, m);

    let act = actuals(conn, &mut conv, &b, &meta, &from, &to, false)?;
    let alloc = allocations(conn, b.id, period_key, period_key)?;

    // actual income & planned income for this period (base for percentage / 50-30-20)
    let sum_where = |kind: AccountKind, f: &dyn Fn(AccountId) -> i64| -> i64 {
        meta.iter()
            .filter(|(_, c)| c.kind == kind && c.in_budget)
            .map(|(id, _)| f(*id))
            .sum()
    };
    let actual_income = sum_where(AccountKind::Income, &|id| {
        act.get(&(id, String::new())).copied().unwrap_or(0)
    });
    let planned_income_raw = sum_where(AccountKind::Income, &|id| {
        alloc
            .get(&(id, period_key.to_string()))
            .map(|a| a.planned)
            .unwrap_or(0)
    });
    let base_income = if planned_income_raw > 0 {
        planned_income_raw
    } else {
        actual_income
    };

    // carried-in per category (monthly budgets with rollover, or envelopes)
    let mut carried: BTreeMap<AccountId, i64> = BTreeMap::new();
    let carries =
        b.period_kind == "monthly" && (b.rollover_mode != "none" || b.method == "envelope");
    if carries && b.start_period.as_str() < period_key {
        let mode = if b.method == "envelope" {
            "all"
        } else {
            b.rollover_mode.as_str()
        };
        let last_prior = prior_month(period_key)?;
        let months = ym_range(&b.start_period, &last_prior)?;
        if !months.is_empty() {
            let (first_day, _) = month_range(&b.start_period)?;
            let (_, last_day) = month_range(&last_prior)?;
            let hist_act = actuals(conn, &mut conv, &b, &meta, &first_day, &last_day, true)?;
            let hist_alloc = allocations(conn, b.id, &b.start_period, &last_prior)?;
            for m in &months {
                let inc_actual: i64 = sum_where(AccountKind::Income, &|id| {
                    hist_act.get(&(id, m.clone())).copied().unwrap_or(0)
                });
                let inc_planned: i64 = sum_where(AccountKind::Income, &|id| {
                    hist_alloc
                        .get(&(id, m.clone()))
                        .map(|a| a.planned)
                        .unwrap_or(0)
                });
                let base = if inc_planned > 0 {
                    inc_planned
                } else {
                    inc_actual
                };
                for (id, _) in meta
                    .iter()
                    .filter(|(_, c)| c.kind == AccountKind::Expense && c.in_budget)
                {
                    let planned = effective_planned(
                        &b.method,
                        hist_alloc
                            .get(&(*id, m.clone()))
                            .copied()
                            .unwrap_or_default(),
                        base,
                    );
                    let actual = hist_act.get(&(*id, m.clone())).copied().unwrap_or(0);
                    let carried_in = carried.get(id).copied().unwrap_or(0);
                    let avail = carried_in + planned - actual;
                    let next = match mode {
                        "unused" => avail.max(0),
                        _ => avail,
                    };
                    if next != 0 || carried.contains_key(id) {
                        carried.insert(*id, next);
                    }
                }
            }
        }
    }

    // prior-year actuals for comparison
    let prior_year: Option<BTreeMap<(AccountId, String), i64>> = match b.period_kind.as_str() {
        "monthly" => {
            let py = ym_add(period_key, -12)?;
            let (f, t) = month_range(&py)?;
            Some(actuals(conn, &mut conv, &b, &meta, &f, &t, false)?)
        }
        "annual" => {
            let y: i32 = period_key.parse().unwrap_or(0) - 1;
            Some(actuals(
                conn,
                &mut conv,
                &b,
                &meta,
                &format!("{y:04}-01-01"),
                &format!("{y:04}-12-31"),
                false,
            )?)
        }
        _ => None,
    };

    // forecast fraction
    let (fd, td) = (parse_date(&from)?, parse_date(&to)?);
    let total_days = (td - fd).whole_days() + 1;
    let tdy = parse_date(&today)?;
    let elapsed = ((tdy - fd).whole_days() + 1).clamp(0, total_days);
    let buckets_map = list_buckets(conn)?;

    let mut rows = vec![];
    for (id, c) in &meta {
        if !c.in_budget {
            continue;
        }
        let a = alloc.get(&(*id, period_key.to_string())).copied();
        let planned = effective_planned(&b.method, a.unwrap_or_default(), base_income);
        let actual = act.get(&(*id, String::new())).copied().unwrap_or(0);
        let carried_in = if c.kind == AccountKind::Expense {
            carried.get(id).copied().unwrap_or(0)
        } else {
            0
        };
        if planned == 0 && actual == 0 && carried_in == 0 && a.is_none() {
            continue;
        }
        if c.archived && planned == 0 && actual == 0 && carried_in == 0 {
            continue;
        }
        let avail = carried_in + planned;
        let remaining = if c.kind == AccountKind::Expense {
            avail - actual
        } else {
            planned - actual
        };
        let forecast = if elapsed >= total_days || total_days == 0 {
            actual
        } else if elapsed == 0 {
            if c.kind == AccountKind::Expense {
                planned.max(actual)
            } else {
                planned
            }
        } else {
            i64::try_from(
                (Decimal::from(actual) * Decimal::from(total_days) / Decimal::from(elapsed))
                    .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointNearestEven),
            )
            .unwrap_or(actual)
            .max(actual)
        };
        let pct_used = if avail > 0 {
            Some((Decimal::from(actual) * Decimal::from(100) / Decimal::from(avail)).round_dp(1))
        } else {
            None
        };
        let status = if c.kind == AccountKind::Income {
            if planned > 0 && actual >= planned {
                "ok"
            } else if planned > 0 {
                "warning"
            } else {
                "ok"
            }
        } else if avail == 0 && actual > 0 {
            "unbudgeted"
        } else if remaining < 0 {
            "over"
        } else if pct_used.is_some_and(|p| p >= Decimal::from(85)) {
            "warning"
        } else {
            "ok"
        };
        rows.push(PlannerRow {
            category_id: *id,
            name: c.name.clone(),
            kind: c.kind,
            parent_id: c.parent_id,
            planned: z(planned),
            actual: z(actual),
            carried_in: z(carried_in),
            remaining: z(remaining),
            forecast: z(forecast),
            pct_used,
            status: status.into(),
            prior_year_actual: prior_year
                .as_ref()
                .map(|m| z(m.get(&(*id, String::new())).copied().unwrap_or(0))),
            percent: a.and_then(|x| x.percent),
            bucket: buckets_map.get(id).cloned(),
        });
    }
    rows.sort_by(|a, b2| {
        (a.kind != AccountKind::Income)
            .cmp(&(b2.kind != AccountKind::Income))
            .then(a.name.to_lowercase().cmp(&b2.name.to_lowercase()))
    });

    let sum = |kind: AccountKind, f: &dyn Fn(&PlannerRow) -> i64| {
        rows.iter().filter(|r| r.kind == kind).map(f).sum::<i64>()
    };
    let totals = Totals {
        planned_income: z(sum(AccountKind::Income, &|r| r.planned.minor())),
        actual_income: z(sum(AccountKind::Income, &|r| r.actual.minor())),
        planned_expenses: z(sum(AccountKind::Expense, &|r| r.planned.minor())),
        actual_expenses: z(sum(AccountKind::Expense, &|r| r.actual.minor())),
    };

    let zero_based = (b.method == "zero_based").then(|| {
        let un = totals.planned_income.minor() - totals.planned_expenses.minor();
        ZeroBased {
            planned_income: totals.planned_income,
            planned_expenses: totals.planned_expenses,
            unallocated: z(un),
            balanced: un == 0,
        }
    });

    let envelope = if b.method == "envelope" {
        let cash = budgetable_cash(conn, &mut conv, &to)?;
        let assigned: i64 = rows
            .iter()
            .filter(|r| r.kind == AccountKind::Expense)
            .map(|r| r.remaining.minor())
            .sum();
        Some(EnvelopeSummary {
            budgetable_cash: z(cash),
            assigned_total: z(assigned),
            unassigned: z(cash - assigned),
            overspent_envelopes: rows
                .iter()
                .filter(|r| r.kind == AccountKind::Expense && r.remaining.minor() < 0)
                .count(),
        })
    } else {
        None
    };

    let (buckets, unbucketed) = if b.method == "fifty_thirty_twenty" {
        let spend = |bk: &str| -> i64 {
            rows.iter()
                .filter(|r| r.kind == AccountKind::Expense && r.bucket.as_deref() == Some(bk))
                .map(|r| r.actual.minor())
                .sum()
        };
        let unb: i64 = rows
            .iter()
            .filter(|r| r.kind == AccountKind::Expense && r.bucket.is_none())
            .map(|r| r.actual.minor())
            .sum();
        let (needs, wants) = (spend("needs"), spend("wants"));
        let savings = base_income - needs - wants - unb;
        let pct = |v: i64| {
            if base_income > 0 {
                Some(
                    (Decimal::from(v) * Decimal::from(100) / Decimal::from(base_income))
                        .round_dp(1),
                )
            } else {
                None
            }
        };
        let mk = |name: &str, tp: i64, actual: i64| BucketRow {
            bucket: name.into(),
            target_pct: tp,
            target: z(pct_of(base_income, Decimal::from(tp))),
            actual: z(actual),
            actual_pct: pct(actual),
        };
        (
            Some(vec![
                mk("needs", 50, needs),
                mk("wants", 30, wants),
                mk("savings", 20, savings),
            ]),
            Some(z(unb)),
        )
    } else {
        (None, None)
    };

    Ok(Planner {
        budget: b,
        period_key: period_key.into(),
        from,
        to,
        rows,
        totals,
        base_income: z(base_income),
        zero_based,
        envelope,
        buckets,
        unbucketed_spending: unbucketed,
        missing_rates: conv.missing.into_iter().collect(),
    })
}

// ---------------------------------------------------------------- editing

fn check_cat(conn: &Connection, category_id: AccountId) -> Result<Account> {
    let c = get_account(conn, category_id)?;
    if !matches!(c.kind, AccountKind::Income | AccountKind::Expense) || !c.include_in_budget {
        return invalid(format!(
            "\"{}\" is not a budgetable income or expense category",
            c.name
        ));
    }
    Ok(c)
}

fn current_planned(conn: &Connection, budget_id: i64, cat: AccountId, key: &str) -> Result<i64> {
    Ok(conn.query_row("SELECT planned_minor FROM budget_allocations WHERE budget_id=?1 AND category_id=?2 AND period_key=?3", params![budget_id, cat, key], |r| r.get(0)).optional()?.unwrap_or(0))
}

fn envelope_guard(conn: &Connection, b: &Budget, key: &str, today: &str) -> Result<()> {
    if b.method != "envelope" {
        return Ok(());
    }
    if let Some(e) = planner(conn, b.id, key, today)?.envelope {
        if e.unassigned.minor() < 0 {
            return invalid(format!(
                "that would assign {} more money than you have available to budget; reduce the amount or add income first",
                crate::budget::fmt_minor(-e.unassigned.minor(), b.currency)
            ));
        }
    }
    Ok(())
}

pub(crate) fn fmt_minor(minor: i64, cur: Currency) -> String {
    Money::new(cur, minor).to_string()
}

/// Set one category's planned amount (and optionally a percentage) for a period.
/// Envelope budgets refuse allocations that would create money out of nothing.
pub fn set_allocation(
    conn: &mut Connection,
    budget_id: i64,
    category_id: AccountId,
    period_key: &str,
    planned: Money,
    percent: Option<Decimal>,
    today: &str,
) -> Result<()> {
    let b = get_budget(conn, budget_id)?;
    if b.is_archived {
        return invalid("this budget is archived");
    }
    period_bounds(&b, period_key)?;
    check_cat(conn, category_id)?;
    if planned.currency() != b.currency {
        return invalid(format!("amounts in this budget are in {}", b.currency));
    }
    if planned.minor() < 0 {
        return invalid("planned amounts cannot be negative");
    }
    if let Some(p) = percent {
        if p < Decimal::ZERO || p > Decimal::from(100) {
            return invalid("percent must be between 0 and 100");
        }
    }
    let tx = conn.transaction()?;
    let before = current_planned(&tx, budget_id, category_id, period_key)?;
    tx.execute(
        "INSERT INTO budget_allocations (budget_id, category_id, period_key, planned_minor, percent) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(budget_id, category_id, period_key) DO UPDATE SET planned_minor = excluded.planned_minor, percent = excluded.percent",
        params![budget_id, category_id, period_key, planned.minor(), percent.map(|p| p.to_string())],
    )?;
    if planned.minor() > before {
        envelope_guard(&tx, &b, period_key, today)?;
    }
    tx.commit()?;
    Ok(())
}

/// Move planned money between two categories in one period (total unchanged).
pub fn transfer_allocation(
    conn: &mut Connection,
    budget_id: i64,
    period_key: &str,
    from: AccountId,
    to: AccountId,
    amount: Money,
) -> Result<()> {
    let b = get_budget(conn, budget_id)?;
    period_bounds(&b, period_key)?;
    if from == to || amount.minor() <= 0 || amount.currency() != b.currency {
        return invalid(
            "choose two different categories and a positive amount in the budget currency",
        );
    }
    let (cf, ct) = (check_cat(conn, from)?, check_cat(conn, to)?);
    if cf.kind != ct.kind {
        return invalid("money can only move between categories of the same kind");
    }
    let tx = conn.transaction()?;
    let have = current_planned(&tx, budget_id, from, period_key)?;
    if have < amount.minor() {
        return invalid(format!(
            "\"{}\" only has {} planned",
            cf.name,
            fmt_minor(have, b.currency)
        ));
    }
    let upsert = "INSERT INTO budget_allocations (budget_id, category_id, period_key, planned_minor) VALUES (?1,?2,?3,?4)
                  ON CONFLICT(budget_id, category_id, period_key) DO UPDATE SET planned_minor = planned_minor + ?4";
    tx.execute("UPDATE budget_allocations SET planned_minor = ?4 WHERE budget_id=?1 AND category_id=?2 AND period_key=?3", params![budget_id, from, period_key, have - amount.minor()])?;
    tx.execute(upsert, params![budget_id, to, period_key, amount.minor()])?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'budget_transfer', ?2)",
        (
            now_rfc3339(),
            format!(
                "budget {budget_id} {period_key}: {} -> {}",
                cf.name, ct.name
            ),
        ),
    )?;
    tx.commit()?;
    Ok(())
}

/// Copy a period's allocations onto another (template). Without `overwrite`, existing targets are kept.
pub fn copy_period(
    conn: &mut Connection,
    budget_id: i64,
    from_key: &str,
    to_key: &str,
    overwrite: bool,
    today: &str,
) -> Result<usize> {
    let b = get_budget(conn, budget_id)?;
    period_bounds(&b, from_key)?;
    period_bounds(&b, to_key)?;
    if from_key == to_key {
        return invalid("choose a different period to copy from");
    }
    let tx = conn.transaction()?;
    let sql = if overwrite {
        "INSERT INTO budget_allocations (budget_id, category_id, period_key, planned_minor, percent)
         SELECT budget_id, category_id, ?3, planned_minor, percent FROM budget_allocations WHERE budget_id=?1 AND period_key=?2
         ON CONFLICT(budget_id, category_id, period_key) DO UPDATE SET planned_minor=excluded.planned_minor, percent=excluded.percent"
    } else {
        "INSERT OR IGNORE INTO budget_allocations (budget_id, category_id, period_key, planned_minor, percent)
         SELECT budget_id, category_id, ?3, planned_minor, percent FROM budget_allocations WHERE budget_id=?1 AND period_key=?2"
    };
    let n = tx.execute(sql, params![budget_id, from_key, to_key])?;
    envelope_guard(&tx, &b, to_key, today)?;
    tx.commit()?;
    Ok(n)
}

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub category_id: AccountId,
    pub name: String,
    pub suggested: Money,
    pub current: Money,
}

/// Average monthly spending over the last `lookback` full months before `period_key`,
/// rounded to whole currency units. Suggestions are never applied automatically.
pub fn suggest(
    conn: &Connection,
    budget_id: i64,
    period_key: &str,
    lookback: u32,
) -> Result<Vec<Suggestion>> {
    let b = get_budget(conn, budget_id)?;
    if b.period_kind != "monthly" {
        return invalid("suggestions are available for monthly budgets");
    }
    let n = i64::from(lookback.clamp(1, 24));
    parse_ym(period_key)?;
    let (from, _) = month_range(&ym_add(period_key, -n)?)?;
    let (_, to) = month_range(&ym_add(period_key, -1)?)?;
    let meta = category_meta(conn)?;
    let mut conv = Conv::new(conn, b.currency);
    let act = actuals(conn, &mut conv, &b, &meta, &from, &to, false)?;
    let unit = 10i64.pow(b.currency.exponent());
    let cur = b.currency;
    let mut out = vec![];
    for (id, c) in meta
        .iter()
        .filter(|(_, c)| c.kind == AccountKind::Expense && c.in_budget && !c.archived)
    {
        let total = act.get(&(*id, String::new())).copied().unwrap_or(0);
        if total <= 0 {
            continue;
        }
        let avg = Decimal::from(total) / Decimal::from(n);
        let rounded = (avg / Decimal::from(unit))
            .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointNearestEven)
            * Decimal::from(unit);
        out.push(Suggestion {
            category_id: *id,
            name: c.name.clone(),
            suggested: Money::new(cur, i64::try_from(rounded).unwrap_or(0)),
            current: Money::new(cur, current_planned(conn, budget_id, *id, period_key)?),
        });
    }
    out.sort_by(|a, b| {
        b.suggested
            .minor()
            .cmp(&a.suggested.minor())
            .then(a.name.cmp(&b.name))
    });
    Ok(out)
}
