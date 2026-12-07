//! Retirement scenarios: a deterministic year-by-year projection from stated assumptions.
//!
//! This is arithmetic on the numbers you enter, **not a forecast of markets**. There is no
//! randomness: the same inputs always give the same answer, so every figure can be checked
//! by hand. Conventions (all explicit):
//!  * annual steps by age; contributions are added at the **end** of each saving year and
//!    grow by `contribution_growth_pct` each year;
//!  * while retired, the year's net need is withdrawn at the **start** of the year, then the
//!    remainder grows at `return_after_pct`;
//!  * spending and other income are given in today's money and indexed by `inflation_pct`
//!    from today (other income is assumed to be inflation-linked);
//!  * each year's money figures are rounded half-even to the minor unit;
//!  * "today's money" columns divide by cumulative inflation; no taxes, fees or sequence risk.
//!
//! Sensitivity rows rerun the same arithmetic with returns changed by fixed amounts.

use crate::error::{invalid, LedgerError, Result};
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money};
use rusqlite::{params, Connection};
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};

const MAX_AGE: u32 = 110;
/// Upper bound (minor units) for the solvers' searches.
const SEARCH_CAP: i64 = 100_000_000_000;

fn overflow() -> LedgerError {
    LedgerError::Validation("the numbers are too large to project".into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scenario {
    pub current_age: u32,
    pub retirement_age: u32,
    /// The money must cover spending through the year you turn this age (inclusive), so
    /// retiring at 65 and planning to 85 funds 21 years of spending.
    pub plan_to_age: u32,
    pub current_savings: Money,
    /// Saved per year while working (today's amount, grows by `contribution_growth_pct`).
    pub annual_contribution: Money,
    pub contribution_growth_pct: Decimal,
    pub return_before_pct: Decimal,
    pub return_after_pct: Decimal,
    pub inflation_pct: Decimal,
    /// Yearly spending in retirement, in today's money.
    pub spending_today: Money,
    /// Pension or similar per year, in today's money, from `other_income_start_age`.
    pub other_income_today: Money,
    pub other_income_start_age: u32,
}

fn pct(p: Decimal) -> Result<Decimal> {
    p.checked_div(Decimal::from(100)).ok_or_else(overflow)
}
fn round_minor(d: Decimal) -> Result<i64> {
    i64::try_from(d.round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven))
        .map_err(|_| overflow())
}
fn scale(minor: i64, f: Decimal) -> Result<i64> {
    round_minor(Decimal::from(minor).checked_mul(f).ok_or_else(overflow)?)
}

impl Scenario {
    pub fn validate(&self) -> Result<Currency> {
        let cur = self.current_savings.currency();
        for m in [
            self.annual_contribution,
            self.spending_today,
            self.other_income_today,
        ] {
            if m.currency() != cur {
                return invalid("all amounts must be in one currency");
            }
            if m.minor() < 0 {
                return invalid("amounts cannot be negative");
            }
        }
        if self.current_savings.minor() < 0 {
            return invalid("amounts cannot be negative");
        }
        if !(18..=MAX_AGE).contains(&self.current_age) {
            return invalid("current age must be between 18 and 110");
        }
        if self.retirement_age <= self.current_age || self.retirement_age > MAX_AGE {
            return invalid("retirement age must be after your current age (and at most 110)");
        }
        if self.plan_to_age < self.retirement_age || self.plan_to_age > MAX_AGE {
            return invalid(
                "plan the money to last until an age on or after retirement (at most 110)",
            );
        }
        let in_range = |p: Decimal, lo: i64, hi: i64, what: &str| -> Result<()> {
            if p < Decimal::from(lo) || p > Decimal::from(hi) || p.scale() > 4 {
                return invalid(format!(
                    "{what} must be between {lo}% and {hi}% (at most 4 decimals)"
                ));
            }
            Ok(())
        };
        in_range(self.return_before_pct, -20, 50, "return before retirement")?;
        in_range(self.return_after_pct, -20, 50, "return after retirement")?;
        in_range(self.inflation_pct, 0, 15, "inflation")?;
        in_range(self.contribution_growth_pct, -20, 30, "contribution growth")?;
        if self.other_income_start_age > MAX_AGE {
            return invalid("other income start age must be at most 110");
        }
        Ok(cur)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct YearRow {
    pub age: u32,
    pub retired: bool,
    pub start_balance: Money,
    pub contribution: Money,
    /// Need for the year (retirement only), already net of other income.
    pub need: Money,
    /// What was actually withdrawn (less than `need` once the money runs out).
    pub withdrawal: Money,
    pub growth: Money,
    pub end_balance: Money,
    /// End balance in today's money.
    pub end_balance_real: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Projection {
    pub rows: Vec<YearRow>,
    pub balance_at_retirement: Money,
    pub balance_at_retirement_real: Money,
    /// First age at which the year's need could not be fully met.
    pub depleted_age: Option<u32>,
    pub final_balance: Money,
    pub final_balance_real: Money,
    /// Net first-year need at retirement, nominal.
    pub first_year_need: Money,
    pub success: bool,
}

pub fn project(s: &Scenario) -> Result<Projection> {
    let cur = s.validate()?;
    let infl = Decimal::ONE
        .checked_add(pct(s.inflation_pct)?)
        .ok_or_else(overflow)?;
    let g_c = Decimal::ONE
        .checked_add(pct(s.contribution_growth_pct)?)
        .ok_or_else(overflow)?;
    let r_before = pct(s.return_before_pct)?;
    let r_after = pct(s.return_after_pct)?;
    let m = |x: i64| Money::new(cur, x);
    let mut bal = s.current_savings.minor();
    let (mut f_infl, mut f_contrib) = (Decimal::ONE, Decimal::ONE); // factors at age index k
    let mut rows = vec![];
    let (mut at_ret, mut at_ret_real) = (bal, bal);
    let mut depleted: Option<u32> = None;
    let mut first_need = 0i64;
    for age in s.current_age..=s.plan_to_age {
        let start = bal;
        let retired = age >= s.retirement_age;
        if age == s.retirement_age {
            at_ret = bal;
            // factor at retirement age for converting to today's money
            at_ret_real = round_minor(
                Decimal::from(bal)
                    .checked_div(f_infl)
                    .ok_or_else(overflow)?,
            )?;
        }
        let (mut contribution, mut need, mut withdrawal, growth);
        contribution = 0;
        need = 0;
        withdrawal = 0;
        if retired {
            let spend = scale(s.spending_today.minor(), f_infl)?;
            let other = if age >= s.other_income_start_age {
                scale(s.other_income_today.minor(), f_infl)?
            } else {
                0
            };
            need = (spend - other).max(0);
            if age == s.retirement_age {
                first_need = need;
            }
            withdrawal = need.min(bal.max(0));
            if need > withdrawal && depleted.is_none() {
                depleted = Some(age);
            }
            bal -= withdrawal;
            growth = scale(bal, r_after)?;
            bal = bal.checked_add(growth).ok_or_else(overflow)?;
        } else {
            growth = scale(bal, r_before)?;
            bal = bal.checked_add(growth).ok_or_else(overflow)?;
            contribution = scale(s.annual_contribution.minor(), f_contrib)?;
            bal = bal.checked_add(contribution).ok_or_else(overflow)?;
            f_contrib = f_contrib.checked_mul(g_c).ok_or_else(overflow)?;
        }
        // cumulative inflation at the END of this year (age index k+1)
        f_infl = f_infl.checked_mul(infl).ok_or_else(overflow)?;
        let real = round_minor(
            Decimal::from(bal)
                .checked_div(f_infl)
                .ok_or_else(overflow)?,
        )?;
        rows.push(YearRow {
            age,
            retired,
            start_balance: m(start),
            contribution: m(contribution),
            need: m(need),
            withdrawal: m(withdrawal),
            growth: m(growth),
            end_balance: m(bal),
            end_balance_real: m(real),
        });
    }
    let last = rows
        .last()
        .map(|r| (r.end_balance, r.end_balance_real))
        .unwrap_or((m(0), m(0)));
    Ok(Projection {
        rows,
        balance_at_retirement: m(at_ret),
        balance_at_retirement_real: m(at_ret_real),
        depleted_age: depleted,
        final_balance: last.0,
        final_balance_real: last.1,
        first_year_need: m(first_need),
        success: depleted.is_none(),
    })
}

fn succeeds(s: &Scenario) -> Result<bool> {
    Ok(project(s)?.success)
}

/// Largest yearly spending (today's money, in minor units) that still lasts to `plan_to_age`.
pub fn max_sustainable_spending(s: &Scenario) -> Result<Money> {
    let cur = s.validate()?;
    let with = |x: i64| Scenario {
        spending_today: Money::new(cur, x),
        ..s.clone()
    };
    if !succeeds(&with(0))? {
        return Ok(Money::zero(cur));
    }
    let (mut lo, mut hi) = (0i64, SEARCH_CAP);
    if succeeds(&with(hi)).unwrap_or(false) {
        return Ok(Money::new(cur, hi));
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        // an overflow at a huge spending level just means "too much"
        if succeeds(&with(mid)).unwrap_or(false) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(Money::new(cur, lo))
}

/// Smallest extra yearly saving (added to `annual_contribution`) that makes the plan last;
/// `Some(0)` if it already does, `None` if no amount within the search cap is enough.
pub fn additional_contribution_needed(s: &Scenario) -> Result<Option<Money>> {
    let cur = s.validate()?;
    let with = |x: i64| -> Result<Scenario> {
        Ok(Scenario {
            annual_contribution: Money::new(
                cur,
                s.annual_contribution
                    .minor()
                    .checked_add(x)
                    .ok_or_else(overflow)?,
            ),
            ..s.clone()
        })
    };
    if succeeds(s)? {
        return Ok(Some(Money::zero(cur)));
    }
    if !succeeds(&with(SEARCH_CAP / 2)?).unwrap_or(false) {
        return Ok(None);
    }
    let (mut lo, mut hi) = (0i64, SEARCH_CAP / 2);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if succeeds(&with(mid)?).unwrap_or(false) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Ok(Some(Money::new(cur, hi)))
}

#[derive(Debug, Clone, Serialize)]
pub struct Sensitivity {
    pub label: String,
    /// Change applied to both returns, in percentage points.
    pub return_delta: Decimal,
    pub depleted_age: Option<u32>,
    pub final_balance_real: Money,
    pub success: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub projection: Projection,
    /// Most you could spend each year in retirement (today's money) and still reach `plan_to_age`.
    pub sustainable_spending_today: Money,
    pub additional_annual_contribution_needed: Option<Money>,
    pub sensitivity: Vec<Sensitivity>,
}

pub fn analyze(s: &Scenario) -> Result<Analysis> {
    s.validate()?;
    let projection = project(s)?;
    let mut sens = vec![];
    for (label, delta) in [
        ("Returns 2 points lower", -2),
        ("As entered", 0),
        ("Returns 2 points higher", 2),
    ] {
        let d = Decimal::from(delta);
        let mut v = s.clone();
        v.return_before_pct = (s.return_before_pct + d)
            .max(Decimal::from(-20))
            .min(Decimal::from(50));
        v.return_after_pct = (s.return_after_pct + d)
            .max(Decimal::from(-20))
            .min(Decimal::from(50));
        let p = project(&v)?;
        sens.push(Sensitivity {
            label: label.into(),
            return_delta: d,
            depleted_age: p.depleted_age,
            final_balance_real: p.final_balance_real,
            success: p.success,
        });
    }
    Ok(Analysis {
        sustainable_spending_today: max_sustainable_spending(s)?,
        additional_annual_contribution_needed: additional_contribution_needed(s)?,
        projection,
        sensitivity: sens,
    })
}

// ------------------------------------------------------------------ saved scenarios and defaults

#[derive(Debug, Clone, Serialize)]
pub struct SavedScenario {
    pub id: i64,
    pub name: String,
    pub scenario: Scenario,
}

pub fn save(conn: &Connection, name: &str, s: &Scenario) -> Result<i64> {
    s.validate()?;
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 80 {
        return invalid("name must be 1-80 characters");
    }
    let json = serde_json::to_string(s).map_err(|e| LedgerError::Validation(e.to_string()))?;
    let now = now_rfc3339();
    conn.execute(
        "INSERT INTO retirement_scenarios (name, params_json, created_at, updated_at) VALUES (?1,?2,?3,?3)
         ON CONFLICT(name) DO UPDATE SET params_json = excluded.params_json, updated_at = excluded.updated_at",
        params![n, json, now],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM retirement_scenarios WHERE name = ?1",
        [n],
        |r| r.get(0),
    )?)
}

pub fn list(conn: &Connection) -> Result<Vec<SavedScenario>> {
    let mut stmt =
        conn.prepare("SELECT id, name, params_json FROM retirement_scenarios ORDER BY name")?;
    let raw: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, name, j)| {
            Ok(SavedScenario {
                id,
                name,
                scenario: serde_json::from_str(&j).map_err(|e| {
                    LedgerError::Validation(format!("saved scenario #{id} is corrupt: {e}"))
                })?,
            })
        })
        .collect()
}

pub fn delete(conn: &Connection, id: i64) -> Result<()> {
    if conn.execute("DELETE FROM retirement_scenarios WHERE id = ?1", [id])? == 0 {
        return Err(LedgerError::NotFound(format!("scenario #{id}")));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Defaults {
    /// Current value of investment, retirement and brokerage accounts, in the reporting currency.
    pub suggested_savings: Money,
    pub missing_rates: Vec<String>,
}

/// A starting point for "current savings" from the ledger (the user can change it).
pub fn defaults(conn: &Connection, reporting: Currency, today: &str) -> Result<Defaults> {
    let h = crate::valuation::net_worth_history(conn, reporting, today, 1)?;
    let inv = h
        .points
        .first()
        .and_then(|p| p.groups.get(1).copied())
        .unwrap_or(Money::zero(reporting));
    Ok(Defaults {
        suggested_savings: inv,
        missing_rates: h.missing_rates,
    })
}

pub fn get(conn: &Connection, id: i64) -> Result<SavedScenario> {
    list(conn)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| LedgerError::NotFound(format!("scenario #{id}")))
}
