//! Derived balances and dashboard metrics. Nothing here is stored; every figure
//! is recomputed from postings. See docs/FINANCIAL_ENGINE.md for definitions.

use crate::error::Result;
use crate::rates;
use crate::types::*;
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;

const POLICY: RoundingPolicy = RoundingPolicy::HalfEven;

#[derive(Debug, Clone, Serialize)]
pub struct AccountBalance {
    pub account_id: AccountId,
    pub kind: AccountKind,
    pub subtype: String,
    pub currency: Currency,
    /// Signed ledger balance: debit-positive. Liabilities are normally negative.
    pub ledger: Money,
    /// Postings marked cleared or reconciled.
    pub cleared: Money,
    pub reconciled: Money,
    /// For liabilities only: amount owed as a positive number (= -ledger).
    pub owed: Option<Money>,
    pub include_in_networth: bool,
}

pub fn account_balances(conn: &Connection, as_of: Option<&str>) -> Result<Vec<AccountBalance>> {
    let as_of = as_of.map(check_date).transpose()?;
    let mut stmt = conn.prepare(
        "SELECT a.id, a.kind, a.subtype, a.currency, a.include_in_networth,
                COALESCE(SUM(p.amount_minor), 0),
                COALESCE(SUM(CASE WHEN p.status IN ('cleared','reconciled') THEN p.amount_minor END), 0),
                COALESCE(SUM(CASE WHEN p.status = 'reconciled' THEN p.amount_minor END), 0)
         FROM accounts a
         LEFT JOIN postings p ON p.account_id = a.id AND (?1 IS NULL OR p.entry_date <= ?1)
         WHERE a.kind IN ('asset','liability')
         GROUP BY a.id ORDER BY a.sort_order, a.kind, lower(a.name)",
    )?;
    let rows = stmt.query_map([as_of], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (id, kind, subtype, cur, nw, l, c, rc) = row?;
        let cur = Currency::new(&cur)?;
        let kind = AccountKind::parse(&kind)?;
        let ledger = Money::new(cur, l);
        out.push(AccountBalance {
            account_id: id,
            kind,
            subtype,
            currency: cur,
            ledger,
            cleared: Money::new(cur, c),
            reconciled: Money::new(cur, rc),
            owed: if kind == AccountKind::Liability {
                Some(ledger.checked_neg()?)
            } else {
                None
            },
            include_in_networth: nw != 0,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryTotal {
    pub category_id: AccountId,
    pub name: String,
    pub amount: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeriodFlow {
    pub income: Money,
    pub expenses: Money,
    pub net_cash_flow: Money,
    /// (income - expenses) / income as a percentage, None when income is zero.
    pub savings_rate_pct: Option<Decimal>,
    pub by_category: Vec<CategoryTotal>,
    pub missing_rates: Vec<String>,
}

/// Net worth etc. as of a date, valued in `reporting` using rates in effect on
/// that date. Accounts without a rate are excluded and listed in `missing_rates`.
pub fn net_worth(conn: &Connection, reporting: Currency, as_of: &str) -> Result<NetWorth> {
    let as_of = check_date(as_of)?;
    let mut assets = Money::zero(reporting);
    let mut owed = Money::zero(reporting);
    let mut cash = Money::zero(reporting);
    let mut missing: Vec<String> = vec![];
    for b in account_balances(conn, Some(&as_of))?
        .into_iter()
        .filter(|b| b.include_in_networth)
    {
        let Some(v) = rates::convert(conn, b.ledger, reporting, &as_of, POLICY)? else {
            let pair = format!("{}->{}", b.currency, reporting);
            if !missing.contains(&pair) {
                missing.push(pair);
            }
            continue;
        };
        match b.kind {
            AccountKind::Asset => {
                assets = assets.checked_add(v)?;
                if CASH_SUBTYPES.contains(&b.subtype.as_str()) {
                    cash = cash.checked_add(v)?;
                }
            }
            _ => owed = owed.checked_add(v.checked_neg()?)?,
        }
    }
    Ok(NetWorth {
        as_of,
        net_worth: assets.checked_sub(owed)?,
        assets,
        liabilities_owed: owed,
        available_cash: cash,
        missing_rates: missing,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct NetWorth {
    pub as_of: String,
    pub net_worth: Money,
    pub assets: Money,
    pub liabilities_owed: Money,
    pub available_cash: Money,
    pub missing_rates: Vec<String>,
}

/// Income / expense for [from, to] inclusive. Transfers, card payments and
/// principal repayments never appear here because they touch only
/// asset/liability/equity accounts. Refunds reduce expenses. Valuation uses the
/// rate in effect on `to`.
pub fn period_flow(
    conn: &Connection,
    reporting: Currency,
    from: &str,
    to: &str,
) -> Result<PeriodFlow> {
    let (from, to) = (check_date(from)?, check_date(to)?);
    let meta = account_meta(conn)?;
    // Index-only scan grouped by account: account metadata is mapped in Rust.
    let mut stmt = conn.prepare(
        "SELECT account_id, currency, SUM(amount_minor) FROM postings
         WHERE entry_date BETWEEN ?1 AND ?2 GROUP BY account_id, currency",
    )?;
    let rows: Vec<(i64, String, i64)> = stmt
        .query_map((&from, &to), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let (mut income, mut expenses) = (Money::zero(reporting), Money::zero(reporting));
    let mut missing: Vec<String> = vec![];
    let mut cats: BTreeMap<i64, (String, Money)> = BTreeMap::new();
    for (id, cur, sum) in rows {
        let Some((name, kind, _)) = meta.get(&id) else {
            continue;
        };
        if !matches!(kind, AccountKind::Income | AccountKind::Expense) {
            continue;
        }
        let cur = Currency::new(&cur)?;
        // income accounts are credit-normal: flip so income is positive
        let natural = if *kind == AccountKind::Income {
            -sum
        } else {
            sum
        };
        let Some(v) = rates::convert(conn, Money::new(cur, natural), reporting, &to, POLICY)?
        else {
            let pair = format!("{cur}->{reporting}");
            if !missing.contains(&pair) {
                missing.push(pair);
            }
            continue;
        };
        if *kind == AccountKind::Income {
            income = income.checked_add(v)?;
        } else {
            expenses = expenses.checked_add(v)?;
            let e = cats
                .entry(id)
                .or_insert((name.clone(), Money::zero(reporting)));
            e.1 = e.1.checked_add(v)?;
        }
    }
    let mut by_category: Vec<CategoryTotal> = cats
        .into_iter()
        .filter(|(_, (_, m))| !m.is_zero())
        .map(|(id, (name, amount))| CategoryTotal {
            category_id: id,
            name,
            amount,
        })
        .collect();
    by_category.sort_by(|a, b| {
        b.amount
            .minor()
            .cmp(&a.amount.minor())
            .then(a.name.cmp(&b.name))
    });
    let net = income.checked_sub(expenses)?;
    let savings_rate_pct = if income.minor() > 0 {
        Some(
            (Decimal::from(net.minor()) * Decimal::from(100) / Decimal::from(income.minor()))
                .round_dp(1),
        )
    } else {
        None
    };
    Ok(PeriodFlow {
        income,
        expenses,
        net_cash_flow: net,
        savings_rate_pct,
        by_category,
        missing_rates: missing,
    })
}

type AccountMeta = BTreeMap<i64, (String, AccountKind, bool)>;

fn account_meta(conn: &Connection) -> Result<AccountMeta> {
    let mut stmt = conn.prepare("SELECT id, name, kind, include_in_networth FROM accounts")?;
    let rows: Vec<(i64, String, String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<std::result::Result<_, _>>()?;
    rows.into_iter()
        .map(|(id, n, k, nw)| Ok((id, (n, AccountKind::parse(&k)?, nw != 0))))
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct MonthPoint {
    pub month: String,
    pub income: Money,
    pub expenses: Money,
    pub net_worth: Option<Money>,
}

fn month_bounds(ym: (i32, u8)) -> (String, String) {
    let (y, m) = ym;
    let last = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    };
    (
        format!("{y:04}-{m:02}-01"),
        format!("{y:04}-{m:02}-{last:02}"),
    )
}

/// The `months` calendar months ending with the month containing `end_date`.
/// One pass over the postings; net worth is cumulative per currency and valued
/// at each month-end using the rate in effect then (None if any rate is missing).
pub fn monthly_series(
    conn: &Connection,
    reporting: Currency,
    end_date: &str,
    months: u32,
) -> Result<Vec<MonthPoint>> {
    let d = parse_date(end_date)?;
    let (mut y, mut m) = (d.year(), u8::from(d.month()));
    let mut list = vec![];
    for _ in 0..months.clamp(1, 60) {
        list.push((y, m));
        if m == 1 {
            y -= 1;
            m = 12
        } else {
            m -= 1
        }
    }
    list.reverse();
    let first_start = list
        .first()
        .map(|ym| month_bounds(*ym).0)
        .unwrap_or_default();
    let last_end = list
        .last()
        .map(|ym| month_bounds(*ym).1)
        .unwrap_or_default();
    // Baseline net-worth components per currency just before the window...
    let day_before = parse_date(&first_start)?
        .previous_day()
        .map(|d| format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day()));
    let mut cumulative: BTreeMap<Currency, i64> = BTreeMap::new();
    if let Some(day) = day_before {
        for b in account_balances(conn, Some(&day))?
            .into_iter()
            .filter(|b| b.include_in_networth)
        {
            *cumulative.entry(b.currency).or_default() += b.ledger.minor();
        }
    }
    // ...then one index-only scan of the window, grouped by month/account.
    let meta = account_meta(conn)?;
    let mut stmt = conn.prepare(
        "SELECT substr(entry_date, 1, 7), account_id, currency, SUM(amount_minor) FROM postings
         WHERE entry_date BETWEEN ?1 AND ?2 GROUP BY 1, 2, 3 ORDER BY 1",
    )?;
    let rows: Vec<(String, i64, String, i64)> = stmt
        .query_map([&first_start, &last_end], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = vec![];
    let mut idx = 0;
    for ym in list {
        let (from, to) = month_bounds(ym);
        let month = from[..7].to_string();
        let mut flows: BTreeMap<(bool, Currency), i64> = BTreeMap::new(); // (is_income, currency)
        while let Some((mo, acct, cur, sum)) = rows.get(idx) {
            if mo.as_str() > month.as_str() {
                break;
            }
            idx += 1;
            let Some((_, kind, in_nw)) = meta.get(acct) else {
                continue;
            };
            let cur = Currency::new(cur)?;
            match kind {
                AccountKind::Asset | AccountKind::Liability if *in_nw => {
                    *cumulative.entry(cur).or_default() += *sum
                }
                AccountKind::Income => *flows.entry((true, cur)).or_default() += *sum,
                AccountKind::Expense => *flows.entry((false, cur)).or_default() += *sum,
                _ => {}
            }
        }
        let mut income = Money::zero(reporting);
        let mut expenses = Money::zero(reporting);
        for ((is_income, cur), sum) in flows {
            let natural = if is_income { -sum } else { sum };
            // flows are valued at the month-end rate; missing rates drop the amount (flagged by period_flow elsewhere)
            if let Some(v) = rates::convert(conn, Money::new(cur, natural), reporting, &to, POLICY)?
            {
                if is_income {
                    income = income.checked_add(v)?;
                } else {
                    expenses = expenses.checked_add(v)?;
                }
            }
        }
        let mut nw = Some(Money::zero(reporting));
        for (cur, sum) in &cumulative {
            if *sum == 0 {
                continue;
            }
            nw = match (
                nw,
                rates::convert(conn, Money::new(*cur, *sum), reporting, &to, POLICY)?,
            ) {
                (Some(a), Some(b)) => Some(a.checked_add(b)?),
                _ => None,
            };
        }
        out.push(MonthPoint {
            month,
            income,
            expenses,
            net_worth: nw,
        });
    }
    Ok(out)
}

/// Sum of every posting in the ledger per currency (must be zero).
pub fn ledger_trial_balance(conn: &Connection) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT currency, SUM(amount_minor) FROM postings GROUP BY currency ORDER BY currency",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}
