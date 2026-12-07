//! Loan amortization and debt payoff planning.
//!
//! Everything here is derived planning data: it never writes ledger rows. Real
//! payments are recorded as ordinary loan-payment transactions (principal vs
//! interest), optionally prefilled from [`next_payment_split`].
//!
//! Arithmetic: exact `Decimal` for rates and integer minor units for money. Each
//! period's interest is `round_half_even(balance * annual_rate / 12)`; the regular
//! payment is rounded half-even to a minor unit and the last payment is trued up
//! so the balance ends at exactly zero. Interest accrues monthly on the balance
//! at the start of the month; real lenders may use daily accrual, so treat the
//! figures as an estimate to compare against a lender's statement.

use crate::accounts::get_account;
use crate::balances::account_balances;
use crate::dateutil::{add_months_clamped, fmt};
use crate::error::{invalid, LedgerError, Result};
use crate::types::*;
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

const MAX_TERM: u32 = 600;
/// Hard stop for simulations (100 years) so a payment that never covers interest can't loop forever.
const MAX_MONTHS: u32 = 1200;

fn round_minor(d: Decimal) -> Result<i64> {
    i64::try_from(d.round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven))
        .map_err(|_| LedgerError::Validation("amount out of range".into()))
}

fn overflow() -> LedgerError {
    LedgerError::Validation("amount out of range".into())
}

/// Monthly interest in minor units for a balance at an annual percentage rate.
fn month_interest(balance_minor: i64, annual_pct: Decimal) -> Result<i64> {
    let rate = annual_pct
        .checked_div(Decimal::from(1200))
        .ok_or_else(overflow)?;
    round_minor(
        Decimal::from(balance_minor)
            .checked_mul(rate)
            .ok_or_else(overflow)?,
    )
}

fn check_rate(r: Decimal) -> Result<()> {
    if r < Decimal::ZERO || r > Decimal::from(100) {
        return invalid("interest rate must be between 0% and 100%");
    }
    if r.scale() > 4 {
        return invalid("interest rate can have at most 4 decimal places");
    }
    Ok(())
}

/// Level payment that amortizes `principal` over `n` months (rounded half-even).
pub fn level_payment(principal: Money, annual_pct: Decimal, n: u32) -> Result<Money> {
    check_rate(annual_pct)?;
    if n == 0 || n > MAX_TERM {
        return invalid(format!("term must be 1-{MAX_TERM} months"));
    }
    if principal.minor() <= 0 {
        return invalid("principal must be greater than zero");
    }
    let p = Decimal::from(principal.minor());
    let r = annual_pct
        .checked_div(Decimal::from(1200))
        .ok_or_else(overflow)?;
    let minor = if r.is_zero() {
        round_minor(p.checked_div(Decimal::from(n)).ok_or_else(overflow)?)?
    } else {
        let mut factor = Decimal::ONE;
        let base = Decimal::ONE.checked_add(r).ok_or_else(overflow)?;
        for _ in 0..n {
            factor = factor.checked_mul(base).ok_or_else(overflow)?;
        }
        let denom = Decimal::ONE
            .checked_sub(Decimal::ONE.checked_div(factor).ok_or_else(overflow)?)
            .ok_or_else(overflow)?;
        round_minor(
            p.checked_mul(r)
                .and_then(|x| x.checked_div(denom))
                .ok_or_else(overflow)?,
        )?
    };
    Ok(Money::new(principal.currency(), minor.max(1)))
}

#[derive(Debug, Clone, Serialize)]
pub struct ScheduleRow {
    pub n: u32,
    pub date: String,
    pub payment: Money,
    pub interest: Money,
    pub principal: Money,
    pub extra: Money,
    pub balance: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Amortization {
    pub rows: Vec<ScheduleRow>,
    pub regular_payment: Money,
    pub total_interest: Money,
    pub total_paid: Money,
    pub months: u32,
    pub payoff_date: Option<String>,
    /// The balance was not cleared within 100 years (payment too small).
    pub never_paid_off: bool,
}

/// Run a payment schedule from `balance` starting on `first_date`.
/// `term_months`, when given, makes the payment in that month absorb rounding
/// differences (only when there are no extra payments).
pub fn amortize(
    balance: Money,
    annual_pct: Decimal,
    payment: Money,
    extra_monthly: Money,
    first_date: &str,
    term_months: Option<u32>,
) -> Result<Amortization> {
    check_rate(annual_pct)?;
    let cur = balance.currency();
    if payment.currency() != cur || extra_monthly.currency() != cur {
        return invalid("payment, extra payment and balance must share one currency");
    }
    if balance.minor() < 0 || payment.minor() <= 0 || extra_monthly.minor() < 0 {
        return invalid(
            "balance, payment and extra payment must not be negative (payment must be positive)",
        );
    }
    let start = crate::types::parse_date(first_date)?;
    let mut bal = balance.minor();
    let mut rows = vec![];
    let (mut total_interest, mut total_paid) = (0i64, 0i64);
    let mut n = 0u32;
    while bal > 0 && n < MAX_MONTHS {
        n += 1;
        let interest = month_interest(bal, annual_pct)?;
        let mut pay = payment.minor();
        let last_of_term = term_months == Some(n) && extra_monthly.minor() == 0;
        if last_of_term || pay >= bal.checked_add(interest).ok_or_else(overflow)? {
            pay = bal.checked_add(interest).ok_or_else(overflow)?;
        }
        let principal = pay.checked_sub(interest).ok_or_else(overflow)?;
        if principal <= 0 && n == 1 {
            return invalid("the payment does not cover the first month's interest, so the balance would never fall");
        }
        let after_regular = bal.checked_sub(principal).ok_or_else(overflow)?;
        let extra = extra_monthly.minor().min(after_regular.max(0));
        let new_bal = after_regular - extra;
        total_interest = total_interest.checked_add(interest).ok_or_else(overflow)?;
        total_paid = total_paid
            .checked_add(pay)
            .and_then(|t| t.checked_add(extra))
            .ok_or_else(overflow)?;
        rows.push(ScheduleRow {
            n,
            date: fmt(add_months_clamped(start, i64::from(n) - 1)?),
            payment: Money::new(cur, pay),
            interest: Money::new(cur, interest),
            principal: Money::new(cur, principal),
            extra: Money::new(cur, extra),
            balance: Money::new(cur, new_bal),
        });
        bal = new_bal;
    }
    let never = bal > 0;
    Ok(Amortization {
        payoff_date: if never {
            None
        } else {
            rows.last().map(|r| r.date.clone())
        },
        months: n,
        regular_payment: payment,
        total_interest: Money::new(cur, total_interest),
        total_paid: Money::new(cur, total_paid),
        never_paid_off: never,
        rows,
    })
}

// ------------------------------------------------------------------ stored terms

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoanTerms {
    pub account_id: AccountId,
    pub original_principal: Money,
    /// Annual percentage rate, e.g. `6.25`.
    pub annual_rate: Decimal,
    pub term_months: u32,
    /// Contract payment; `None` = the level payment computed from the terms.
    pub scheduled_payment: Option<Money>,
    pub first_payment_date: String,
    pub extra_monthly: Money,
}

fn liability(conn: &Connection, id: AccountId) -> Result<Account> {
    let a = get_account(conn, id)?;
    if a.kind != AccountKind::Liability {
        return invalid("loan terms apply to liability accounts (credit card, mortgage, loan)");
    }
    Ok(a)
}

pub fn set_terms(conn: &Connection, t: &LoanTerms) -> Result<()> {
    let a = liability(conn, t.account_id)?;
    let cur = a
        .currency
        .ok_or_else(|| LedgerError::Validation("account has no currency".into()))?;
    for m in [
        Some(t.original_principal),
        t.scheduled_payment,
        Some(t.extra_monthly),
    ]
    .into_iter()
    .flatten()
    {
        if m.currency() != cur {
            return invalid(format!(
                "all amounts must be in {cur}, the account currency"
            ));
        }
    }
    check_rate(t.annual_rate)?;
    if t.term_months == 0 || t.term_months > MAX_TERM {
        return invalid(format!("term must be 1-{MAX_TERM} months"));
    }
    if t.original_principal.minor() <= 0 {
        return invalid("principal must be greater than zero");
    }
    if t.extra_monthly.minor() < 0 || t.scheduled_payment.is_some_and(|p| p.minor() <= 0) {
        return invalid("payments cannot be negative");
    }
    let first = crate::types::check_date(&t.first_payment_date)?;
    let pay = match t.scheduled_payment {
        Some(p) => p,
        None => level_payment(t.original_principal, t.annual_rate, t.term_months)?,
    };
    // validates "payment covers interest" using the same engine as the schedule
    amortize(
        t.original_principal,
        t.annual_rate,
        pay,
        Money::zero(cur),
        &first,
        t.scheduled_payment.is_none().then_some(t.term_months),
    )?;
    conn.execute(
        "INSERT INTO loan_terms (account_id, original_principal_minor, annual_rate, term_months, scheduled_payment_minor,
            first_payment_date, extra_monthly_minor, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(account_id) DO UPDATE SET original_principal_minor=excluded.original_principal_minor,
            annual_rate=excluded.annual_rate, term_months=excluded.term_months,
            scheduled_payment_minor=excluded.scheduled_payment_minor, first_payment_date=excluded.first_payment_date,
            extra_monthly_minor=excluded.extra_monthly_minor, updated_at=excluded.updated_at",
        params![
            t.account_id,
            t.original_principal.minor(),
            t.annual_rate.to_string(),
            t.term_months,
            t.scheduled_payment.map(|p| p.minor()),
            first,
            t.extra_monthly.minor(),
            now_rfc3339()
        ],
    )?;
    // one source of truth for the rate used elsewhere (debt planner, account page)
    conn.execute(
        "UPDATE accounts SET interest_rate = ?2 WHERE id = ?1",
        params![t.account_id, t.annual_rate.to_string()],
    )?;
    Ok(())
}

pub fn get_terms(conn: &Connection, account_id: AccountId) -> Result<Option<LoanTerms>> {
    let a = get_account(conn, account_id)?;
    let Some(cur) = a.currency else {
        return Ok(None);
    };
    let row = conn
        .query_row(
            "SELECT original_principal_minor, annual_rate, term_months, scheduled_payment_minor, first_payment_date, extra_monthly_minor
             FROM loan_terms WHERE account_id = ?1",
            [account_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?;
    row.map(|(p, rate, term, pay, first, extra)| {
        Ok(LoanTerms {
            account_id,
            original_principal: Money::new(cur, p),
            annual_rate: Decimal::from_str(&rate)
                .map_err(|_| LedgerError::Validation("stored rate is corrupt".into()))?,
            term_months: term,
            scheduled_payment: pay.map(|m| Money::new(cur, m)),
            first_payment_date: first,
            extra_monthly: Money::new(cur, extra),
        })
    })
    .transpose()
}

pub fn delete_terms(conn: &Connection, account_id: AccountId) -> Result<()> {
    if conn.execute("DELETE FROM loan_terms WHERE account_id = ?1", [account_id])? == 0 {
        return Err(LedgerError::NotFound("loan terms".into()));
    }
    Ok(())
}

/// Amount currently owed on a liability (positive), derived from postings.
pub fn owed_now(conn: &Connection, account_id: AccountId) -> Result<Money> {
    let b = account_balances(conn, None)?
        .into_iter()
        .find(|b| b.account_id == account_id)
        .ok_or_else(|| LedgerError::NotFound(format!("account #{account_id}")))?;
    Ok(b.ledger.checked_neg()?)
}

fn regular_payment(t: &LoanTerms) -> Result<Money> {
    match t.scheduled_payment {
        Some(p) => Ok(p),
        None => level_payment(t.original_principal, t.annual_rate, t.term_months),
    }
}

/// First payment date on or after `today` on the loan's monthly anchor.
fn next_due(first: &str, today: &str) -> Result<String> {
    let anchor = crate::types::parse_date(first)?;
    let today = crate::types::parse_date(today)?;
    let mut k = 0i64;
    loop {
        let d = add_months_clamped(anchor, k)?;
        if d >= today {
            return Ok(fmt(d));
        }
        k += 1;
        if k > i64::from(MAX_MONTHS) {
            return Ok(fmt(d));
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LoanProjection {
    pub terms: LoanTerms,
    pub owed: Money,
    pub regular_payment: Money,
    pub next_payment_date: String,
    /// Remaining schedule paying only the regular payment.
    pub baseline: Amortization,
    /// Remaining schedule including the extra monthly amount (None if no extra).
    pub with_extra: Option<Amortization>,
    pub interest_saved: Option<Money>,
    pub months_saved: Option<u32>,
}

/// Remaining schedule for a loan from what is owed *now* (derived from the
/// ledger), optionally with an extra amount each month.
pub fn project(
    conn: &Connection,
    account_id: AccountId,
    today: &str,
    extra_override: Option<Money>,
) -> Result<LoanProjection> {
    let terms = get_terms(conn, account_id)?
        .ok_or_else(|| LedgerError::NotFound("this account has no loan terms yet".into()))?;
    let cur = terms.original_principal.currency();
    let owed = owed_now(conn, account_id)?;
    let pay = regular_payment(&terms)?;
    let next = next_due(&terms.first_payment_date, today)?;
    let extra = extra_override.unwrap_or(terms.extra_monthly);
    if extra.currency() != cur {
        return invalid("extra payment must be in the account currency");
    }
    let baseline = if owed.minor() > 0 {
        amortize(owed, terms.annual_rate, pay, Money::zero(cur), &next, None)?
    } else {
        amortize(
            Money::zero(cur),
            terms.annual_rate,
            pay,
            Money::zero(cur),
            &next,
            None,
        )?
    };
    let with_extra = if extra.minor() > 0 && owed.minor() > 0 {
        Some(amortize(owed, terms.annual_rate, pay, extra, &next, None)?)
    } else {
        None
    };
    let (interest_saved, months_saved) = match &with_extra {
        Some(e) if !baseline.never_paid_off => (
            Some(baseline.total_interest.checked_sub(e.total_interest)?),
            Some(baseline.months.saturating_sub(e.months)),
        ),
        _ => (None, None),
    };
    Ok(LoanProjection {
        terms,
        owed,
        regular_payment: pay,
        next_payment_date: next,
        baseline,
        with_extra,
        interest_saved,
        months_saved,
    })
}

/// Pure calculator for a loan that is not saved (new-loan what-if).
#[derive(Debug, Clone, Deserialize)]
pub struct QuoteRequest {
    pub principal: Money,
    pub annual_rate: Decimal,
    pub term_months: u32,
    pub payment: Option<Money>,
    pub extra_monthly: Option<Money>,
    pub first_payment_date: String,
}

pub fn quote(q: &QuoteRequest) -> Result<Amortization> {
    let pay = match q.payment {
        Some(p) => p,
        None => level_payment(q.principal, q.annual_rate, q.term_months)?,
    };
    amortize(
        q.principal,
        q.annual_rate,
        pay,
        q.extra_monthly
            .unwrap_or(Money::zero(q.principal.currency())),
        &crate::types::check_date(&q.first_payment_date)?,
        // Only the computed level payment is trued up at the end of the term; an explicit
        // payment simply runs until the balance is cleared (shorter or longer than the term).
        q.payment.is_none().then_some(q.term_months),
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentSplit {
    pub payment: Money,
    pub interest: Money,
    pub principal: Money,
}

/// Estimated principal/interest split of the next regular payment, for
/// prefilling a loan-payment transaction. An estimate: confirm with the lender's statement.
pub fn next_payment_split(conn: &Connection, account_id: AccountId) -> Result<PaymentSplit> {
    let terms = get_terms(conn, account_id)?
        .ok_or_else(|| LedgerError::NotFound("this account has no loan terms yet".into()))?;
    let owed = owed_now(conn, account_id)?;
    let pay = regular_payment(&terms)?;
    if owed.minor() <= 0 {
        return invalid("nothing is owed on this loan");
    }
    let interest = month_interest(owed.minor(), terms.annual_rate)?;
    let payment = pay
        .minor()
        .min(owed.minor().checked_add(interest).ok_or_else(overflow)?);
    let cur = pay.currency();
    Ok(PaymentSplit {
        payment: Money::new(cur, payment),
        interest: Money::new(cur, interest.min(payment)),
        principal: Money::new(cur, (payment - interest).max(0)),
    })
}

// ------------------------------------------------------------------ debt payoff planner

#[derive(Debug, Clone, Deserialize)]
pub struct DebtInput {
    pub name: String,
    pub account_id: Option<AccountId>,
    /// Amount owed (positive).
    pub balance: Money,
    pub annual_rate: Decimal,
    pub min_payment: Money,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Strategy {
    /// Highest interest rate first.
    Avalanche,
    /// Smallest balance first.
    Snowball,
    /// The order given (indexes into `debts`).
    Custom { order: Vec<usize> },
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanRequest {
    pub debts: Vec<DebtInput>,
    /// Total paid toward all debts every month (minimums + extra).
    pub monthly_budget: Money,
    pub strategy: Strategy,
    /// The plan's month 1 is the month after this date.
    pub start_date: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Payoff {
    pub name: String,
    pub month: u32,
    pub date: String,
    pub interest_paid: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanMonth {
    pub month: u32,
    pub date: String,
    pub paid: Money,
    pub interest: Money,
    pub balance_after: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanResult {
    pub strategy: String,
    pub months: u32,
    pub debt_free_date: Option<String>,
    pub total_interest: Money,
    pub total_paid: Money,
    pub payoffs: Vec<Payoff>,
    pub timeline: Vec<PlanMonth>,
    /// Not cleared within 100 years at this budget.
    pub never: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanComparison {
    pub chosen: PlanResult,
    pub avalanche: PlanResult,
    pub snowball: PlanResult,
    /// Only the minimum payments (no extra).
    pub minimum_only: PlanResult,
}

fn validate_plan(r: &PlanRequest) -> Result<Currency> {
    let Some(first) = r.debts.first() else {
        return invalid("add at least one debt");
    };
    if r.debts.len() > 50 {
        return invalid("at most 50 debts");
    }
    let cur = first.balance.currency();
    let mut mins = 0i64;
    for d in &r.debts {
        check_rate(d.annual_rate)?;
        if d.balance.currency() != cur
            || d.min_payment.currency() != cur
            || r.monthly_budget.currency() != cur
        {
            return invalid(
                "all debts and the budget must be in one currency; plan each currency separately",
            );
        }
        if d.balance.minor() <= 0 {
            return invalid(format!(
                "\"{}\": the balance owed must be greater than zero",
                d.name
            ));
        }
        if d.min_payment.minor() < 0 {
            return invalid("minimum payments cannot be negative");
        }
        mins = mins
            .checked_add(d.min_payment.minor())
            .ok_or_else(overflow)?;
    }
    if r.monthly_budget.minor() < mins {
        return invalid("the monthly budget is less than the minimum payments combined");
    }
    if let Strategy::Custom { order } = &r.strategy {
        let mut seen = vec![false; r.debts.len()];
        for i in order {
            match seen.get_mut(*i) {
                Some(s) if !*s => *s = true,
                _ => return invalid("custom order must list each debt once"),
            }
        }
        if order.len() != r.debts.len() {
            return invalid("custom order must list every debt");
        }
    }
    Ok(cur)
}

fn simulate(r: &PlanRequest, cur: Currency) -> Result<PlanResult> {
    let start = crate::types::parse_date(&crate::types::check_date(&r.start_date)?)?;
    let n = r.debts.len();
    let mut bal: Vec<i64> = r.debts.iter().map(|d| d.balance.minor()).collect();
    let mut interest_paid = vec![0i64; n];
    let mut payoff_month: Vec<Option<u32>> = vec![None; n];
    let (mut total_interest, mut total_paid) = (0i64, 0i64);
    let mut timeline = vec![];
    let mut month = 0u32;
    while bal.iter().any(|b| *b > 0) && month < MAX_MONTHS {
        month += 1;
        let mut month_interest_sum = 0i64;
        for (i, d) in r.debts.iter().enumerate() {
            let b = bal.get(i).copied().unwrap_or(0);
            if b > 0 {
                let int = month_interest(b, d.annual_rate)?;
                if let Some(x) = bal.get_mut(i) {
                    *x = b.checked_add(int).ok_or_else(overflow)?;
                }
                if let Some(x) = interest_paid.get_mut(i) {
                    *x += int;
                }
                month_interest_sum += int;
            }
        }
        let mut left = r.monthly_budget.minor();
        let mut paid = 0i64;
        for (i, d) in r.debts.iter().enumerate() {
            let b = bal.get(i).copied().unwrap_or(0);
            let pay = d.min_payment.minor().min(b).min(left);
            if let Some(x) = bal.get_mut(i) {
                *x -= pay;
            }
            left -= pay;
            paid += pay;
        }
        // Extra money goes to targets in strategy order (re-evaluated monthly).
        let mut order: Vec<usize> = (0..n)
            .filter(|i| bal.get(*i).copied().unwrap_or(0) > 0)
            .collect();
        match &r.strategy {
            Strategy::Avalanche => order.sort_by(|a, b| {
                let (da, db) = (r.debts.get(*a), r.debts.get(*b));
                let ra = da.map_or(Decimal::ZERO, |d| d.annual_rate);
                let rb = db.map_or(Decimal::ZERO, |d| d.annual_rate);
                rb.cmp(&ra)
                    .then(bal.get(*a).cmp(&bal.get(*b)))
                    .then(a.cmp(b))
            }),
            Strategy::Snowball => {
                order.sort_by(|a, b| bal.get(*a).cmp(&bal.get(*b)).then(a.cmp(b)))
            }
            Strategy::Custom { order: o } => {
                order.sort_by_key(|i| o.iter().position(|x| x == i).unwrap_or(usize::MAX));
            }
        }
        for i in order {
            if left <= 0 {
                break;
            }
            let b = bal.get(i).copied().unwrap_or(0);
            let pay = left.min(b);
            if let Some(x) = bal.get_mut(i) {
                *x -= pay;
            }
            left -= pay;
            paid += pay;
        }
        for i in 0..n {
            if bal.get(i).copied().unwrap_or(1) == 0
                && payoff_month.get(i).copied().flatten().is_none()
            {
                if let Some(x) = payoff_month.get_mut(i) {
                    *x = Some(month);
                }
            }
        }
        total_interest += month_interest_sum;
        total_paid += paid;
        timeline.push(PlanMonth {
            month,
            date: fmt(add_months_clamped(start, i64::from(month))?),
            paid: Money::new(cur, paid),
            interest: Money::new(cur, month_interest_sum),
            balance_after: Money::new(cur, bal.iter().sum()),
        });
    }
    let never = bal.iter().any(|b| *b > 0);
    let mut payoffs = vec![];
    for (i, d) in r.debts.iter().enumerate() {
        if let Some(m) = payoff_month.get(i).copied().flatten() {
            payoffs.push(Payoff {
                name: d.name.clone(),
                month: m,
                date: fmt(add_months_clamped(start, i64::from(m))?),
                interest_paid: Money::new(cur, interest_paid.get(i).copied().unwrap_or(0)),
            });
        }
    }
    payoffs.sort_by_key(|p| p.month);
    Ok(PlanResult {
        strategy: match &r.strategy {
            Strategy::Avalanche => "avalanche",
            Strategy::Snowball => "snowball",
            Strategy::Custom { .. } => "custom",
        }
        .into(),
        months: month,
        debt_free_date: if never {
            None
        } else {
            timeline.last().map(|t| t.date.clone())
        },
        total_interest: Money::new(cur, total_interest),
        total_paid: Money::new(cur, total_paid),
        payoffs,
        timeline,
        never,
    })
}

/// Simulate the chosen strategy and the standard alternatives side by side.
pub fn plan(r: &PlanRequest) -> Result<PlanComparison> {
    let cur = validate_plan(r)?;
    let with = |strategy: Strategy, budget: Money| PlanRequest {
        debts: r.debts.clone(),
        monthly_budget: budget,
        strategy,
        start_date: r.start_date.clone(),
    };
    let mins: i64 = r.debts.iter().map(|d| d.min_payment.minor()).sum();
    Ok(PlanComparison {
        chosen: simulate(r, cur)?,
        avalanche: simulate(&with(Strategy::Avalanche, r.monthly_budget), cur)?,
        snowball: simulate(&with(Strategy::Snowball, r.monthly_budget), cur)?,
        minimum_only: simulate(&with(Strategy::Avalanche, Money::new(cur, mins)), cur)?,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct DebtRow {
    pub account_id: AccountId,
    pub name: String,
    pub subtype: String,
    pub owed: Money,
    pub annual_rate: Option<Decimal>,
    /// From saved loan terms; None means the user must supply a minimum payment.
    pub min_payment: Option<Money>,
    pub has_terms: bool,
}

/// Liability accounts with a balance owed, with whatever rate/payment is on file.
pub fn debts_overview(conn: &Connection) -> Result<Vec<DebtRow>> {
    let mut out = vec![];
    for b in account_balances(conn, None)? {
        if b.kind != AccountKind::Liability || b.ledger.minor() >= 0 {
            continue;
        }
        let a = get_account(conn, b.account_id)?;
        let terms = get_terms(conn, b.account_id)?;
        out.push(DebtRow {
            account_id: b.account_id,
            name: a.name,
            subtype: a.subtype,
            owed: b.ledger.checked_neg()?,
            annual_rate: terms.as_ref().map(|t| t.annual_rate).or(a.interest_rate),
            min_payment: terms.as_ref().map(regular_payment).transpose()?,
            has_terms: terms.is_some(),
        });
    }
    Ok(out)
}
