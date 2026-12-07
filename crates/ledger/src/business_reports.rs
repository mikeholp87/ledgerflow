//! Business reports: profit and loss, receivables aging, sales tax, tax organisation, overview.
//!
//! Basis (stated on every report): entries classified *business*, as dated. Invoice income is
//! recognised when the invoice is issued (a voided invoice nets out through its business-classified
//! reversal); expenses when recorded. Foreign-currency amounts are valued at each month-end's rate;
//! a missing rate leaves the amount out and lists the pair (never 0 or 1:1). These are organising
//! aids for you and your accountant, not tax advice or statutory statements.

use crate::dateutil::{month_range, ym_add, ym_range};
use crate::error::{invalid, Result};
use crate::invoicing::{self, ListFilter};
use crate::rates;
use crate::types::*;
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

const POLICY: RoundingPolicy = RoundingPolicy::HalfEven;
pub const BASIS: &str = "Business-classified transactions as dated. Invoice income is recognised when the invoice is issued; expenses when recorded. Not a statutory statement or tax advice.";

// ------------------------------------------------------------------ fiscal year

#[derive(Debug, Clone, Serialize)]
pub struct FiscalYear {
    pub from: String,
    pub to: String,
    pub label: String,
}

/// The fiscal year containing `date`, using the workspace's start month.
pub fn fiscal_year(conn: &Connection, date: &str) -> Result<FiscalYear> {
    let d = parse_date(&check_date(date)?)?;
    let start_month: i64 = conn.query_row(
        "SELECT fiscal_year_start_month FROM workspace WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    let (y, m) = (i64::from(d.year()), i64::from(u8::from(d.month())));
    let start_year = if m >= start_month { y } else { y - 1 };
    let from_ym = format!("{start_year:04}-{start_month:02}");
    let (from, _) = month_range(&from_ym)?;
    let (_, to) = month_range(&ym_add(&from_ym, 11)?)?;
    let label = if start_month == 1 {
        format!("{start_year}")
    } else {
        format!("FY {start_year}–{}", start_year + 1)
    };
    Ok(FiscalYear { from, to, label })
}

// ------------------------------------------------------------------ profit and loss

#[derive(Debug, Clone, Serialize)]
pub struct PnlLine {
    pub category_id: AccountId,
    pub name: String,
    pub tax_label: Option<String>,
    pub months: Vec<Money>,
    pub total: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pnl {
    pub from: String,
    pub to: String,
    pub currency: Currency,
    pub months: Vec<String>,
    pub income: Vec<PnlLine>,
    pub expenses: Vec<PnlLine>,
    pub income_by_month: Vec<Money>,
    pub expenses_by_month: Vec<Money>,
    pub net_by_month: Vec<Money>,
    pub income_total: Money,
    pub expenses_total: Money,
    pub net_total: Money,
    pub missing_rates: Vec<String>,
    pub basis: String,
    pub generated_at: String,
}

#[allow(clippy::type_complexity)]
pub fn profit_and_loss(
    conn: &Connection,
    reporting: Currency,
    from: &str,
    to: &str,
) -> Result<Pnl> {
    let (from, to) = (check_date(from)?, check_date(to)?);
    if from > to {
        return invalid("the start date is after the end date");
    }
    let months = ym_range(
        from.get(..7).unwrap_or_default(),
        to.get(..7).unwrap_or_default(),
    )?;
    if months.len() > 60 {
        return invalid("choose a period of at most 5 years");
    }
    let mut stmt = conn.prepare(
        "SELECT substr(p.entry_date, 1, 7), p.account_id, a.name, a.kind, p.currency, SUM(p.amount_minor), l.label
         FROM postings p
           JOIN journal_entries e ON e.id = p.entry_id
           JOIN accounts a ON a.id = p.account_id
           LEFT JOIN category_tax_labels l ON l.category_id = a.id
         WHERE e.classification = 'business' AND a.kind IN ('income','expense') AND p.entry_date BETWEEN ?1 AND ?2
         GROUP BY 1, 2, 5",
    )?;
    let rows: Vec<(
        String,
        AccountId,
        String,
        String,
        String,
        i64,
        Option<String>,
    )> = stmt
        .query_map([&from, &to], |r| {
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
    let idx: HashMap<&str, usize> = months
        .iter()
        .enumerate()
        .map(|(i, m)| (m.as_str(), i))
        .collect();
    let n = months.len();
    let mut missing: Vec<String> = vec![];
    let mut cache: HashMap<(Currency, String), Option<Decimal>> = HashMap::new();
    let mut inc: BTreeMap<AccountId, (String, Option<String>, Vec<i64>)> = BTreeMap::new();
    let mut exp: BTreeMap<AccountId, (String, Option<String>, Vec<i64>)> = BTreeMap::new();
    for (ym, acct, name, kind, cur, sum, label) in rows {
        let cur = Currency::new(&cur)?;
        let natural = if kind == "income" { -sum } else { sum };
        let value = if cur == reporting {
            natural
        } else {
            let (_, mend) = month_range(&ym)?;
            let at = if mend.as_str() > to.as_str() {
                to.clone()
            } else {
                mend
            };
            let rate = match cache.get(&(cur, at.clone())) {
                Some(r) => *r,
                None => {
                    let r = rates::rate_on(conn, cur, reporting, &at)?.map(|i| i.rate);
                    cache.insert((cur, at.clone()), r);
                    r
                }
            };
            match rate {
                Some(r) => Money::new(cur, natural)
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
        let Some(&i) = idx.get(ym.as_str()) else {
            continue;
        };
        let map = if kind == "income" { &mut inc } else { &mut exp };
        let e = map.entry(acct).or_insert_with(|| (name, label, vec![0; n]));
        if let Some(slot) = e.2.get_mut(i) {
            *slot += value;
        }
    }
    let m = |x: i64| Money::new(reporting, x);
    let lines = |map: BTreeMap<AccountId, (String, Option<String>, Vec<i64>)>| -> Vec<PnlLine> {
        let mut v: Vec<PnlLine> = map
            .into_iter()
            .map(|(id, (name, label, per))| PnlLine {
                category_id: id,
                name,
                tax_label: label,
                total: m(per.iter().sum()),
                months: per.into_iter().map(m).collect(),
            })
            .collect();
        v.sort_by(|a, b| {
            b.total
                .minor()
                .cmp(&a.total.minor())
                .then(a.name.cmp(&b.name))
        });
        v
    };
    let (income, expenses) = (lines(inc), lines(exp));
    let col = |ls: &[PnlLine], i: usize| {
        ls.iter()
            .map(|l| l.months.get(i).map_or(0, |x| x.minor()))
            .sum::<i64>()
    };
    let income_by_month: Vec<Money> = (0..n).map(|i| m(col(&income, i))).collect();
    let expenses_by_month: Vec<Money> = (0..n).map(|i| m(col(&expenses, i))).collect();
    let net_by_month: Vec<Money> = income_by_month
        .iter()
        .zip(&expenses_by_month)
        .map(|(a, b)| m(a.minor() - b.minor()))
        .collect();
    let it: i64 = income.iter().map(|l| l.total.minor()).sum();
    let et: i64 = expenses.iter().map(|l| l.total.minor()).sum();
    Ok(Pnl {
        from,
        to,
        currency: reporting,
        months,
        income,
        expenses,
        income_by_month,
        expenses_by_month,
        net_by_month,
        income_total: m(it),
        expenses_total: m(et),
        net_total: m(it - et),
        missing_rates: missing,
        basis: BASIS.into(),
        generated_at: now_rfc3339(),
    })
}

// ------------------------------------------------------------------ receivables aging

#[derive(Debug, Clone, Serialize)]
pub struct AgingRow {
    pub client_id: i64,
    pub client_name: String,
    pub currency: Currency,
    /// Not yet due.
    pub current: Money,
    pub d1_30: Money,
    pub d31_60: Money,
    pub d61_90: Money,
    pub d90_plus: Money,
    pub total: Money,
    pub invoices: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Aging {
    pub as_of: String,
    pub rows: Vec<AgingRow>,
    /// One total row per currency.
    pub totals: Vec<AgingRow>,
}

#[allow(clippy::type_complexity)]
pub fn receivables_aging(conn: &Connection, today: &str) -> Result<Aging> {
    let today = check_date(today)?;
    let open = invoicing::list(
        conn,
        &ListFilter {
            status: Some("open".into()),
            ..Default::default()
        },
        &today,
    )?;
    let mut by: BTreeMap<(String, i64, Currency), ([i64; 5], i64, i64)> = BTreeMap::new();
    for i in open {
        let b = match i.days_overdue {
            0 => 0,
            1..=30 => 1,
            31..=60 => 2,
            61..=90 => 3,
            _ => 4,
        };
        let e = by
            .entry((i.client_name.clone(), i.client_id, i.currency))
            .or_default();
        if let Some(s) = e.0.get_mut(b) {
            *s += i.balance.minor();
        }
        e.1 += i.balance.minor();
        e.2 += 1;
    }
    let mk = |id: i64, name: &str, cur: Currency, v: &[i64; 5], total: i64, n: i64| {
        let m = |x: i64| Money::new(cur, x);
        AgingRow {
            client_id: id,
            client_name: name.to_string(),
            currency: cur,
            current: m(v[0]),
            d1_30: m(v[1]),
            d31_60: m(v[2]),
            d61_90: m(v[3]),
            d90_plus: m(v[4]),
            total: m(total),
            invoices: n,
        }
    };
    let mut rows = vec![];
    let mut totals: BTreeMap<Currency, ([i64; 5], i64, i64)> = BTreeMap::new();
    for ((name, id, cur), (v, total, n)) in &by {
        rows.push(mk(*id, name, *cur, v, *total, *n));
        let t = totals.entry(*cur).or_default();
        for (acc, x) in t.0.iter_mut().zip(v.iter()) {
            *acc += *x;
        }
        t.1 += total;
        t.2 += n;
    }
    Ok(Aging {
        as_of: today,
        rows,
        totals: totals
            .into_iter()
            .map(|(c, (v, t, n))| mk(0, "Total", c, &v, t, n))
            .collect(),
    })
}

// ------------------------------------------------------------------ sales tax

#[derive(Debug, Clone, Serialize)]
pub struct SalesTaxRow {
    pub currency: Currency,
    pub name: String,
    pub rate: Decimal,
    pub taxable: Money,
    pub tax: Money,
    pub invoices: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SalesTaxSummary {
    pub from: String,
    pub to: String,
    pub rows: Vec<SalesTaxRow>,
    /// Sales tax currently owed per currency (the ledger balance of "Sales tax payable").
    pub payable: Vec<Money>,
}

/// Tax charged on invoices issued in the period (voided invoices excluded), by rate.
pub fn sales_tax_summary(
    conn: &Connection,
    from: &str,
    to: &str,
    today: &str,
) -> Result<SalesTaxSummary> {
    let (from, to) = (check_date(from)?, check_date(to)?);
    let invs = invoicing::list(
        conn,
        &ListFilter {
            from: Some(from.clone()),
            to: Some(to.clone()),
            ..Default::default()
        },
        today,
    )?;
    let mut acc: BTreeMap<(Currency, String, Decimal), (i64, i64, i64)> = BTreeMap::new();
    for i in invs
        .iter()
        .filter(|i| matches!(i.status.as_str(), "unpaid" | "partial" | "paid"))
    {
        let d = invoicing::get(conn, i.id, today)?;
        for t in d.tax_lines {
            let e = acc.entry((d.currency, t.name.clone(), t.rate)).or_default();
            e.0 += t.taxable.minor();
            e.1 += t.tax.minor();
            e.2 += 1;
        }
    }
    let rows = acc
        .into_iter()
        .map(|((cur, name, rate), (taxable, tax, n))| SalesTaxRow {
            currency: cur,
            name,
            rate,
            taxable: Money::new(cur, taxable),
            tax: Money::new(cur, tax),
            invoices: n,
        })
        .collect();
    let mut stmt = conn.prepare(
        "SELECT a.currency, COALESCE(SUM(p.amount_minor), 0) FROM accounts a LEFT JOIN postings p ON p.account_id = a.id
         WHERE a.is_system = 1 AND a.subtype = 'sales_tax' GROUP BY a.id ORDER BY a.currency",
    )?;
    let raw: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let payable = raw
        .into_iter()
        .map(|(c, v)| Ok(Money::new(Currency::new(&c)?, -v)))
        .collect::<Result<Vec<_>>>()?;
    Ok(SalesTaxSummary {
        from,
        to,
        rows,
        payable,
    })
}

// ------------------------------------------------------------------ tax organisation

#[derive(Debug, Clone, Serialize)]
pub struct TaxLabelRow {
    pub category_id: AccountId,
    pub name: String,
    pub kind: String,
    pub label: Option<String>,
}

pub fn set_tax_label(conn: &Connection, category_id: AccountId, label: Option<&str>) -> Result<()> {
    let a = crate::accounts::get_account(conn, category_id)?;
    if !matches!(a.kind, AccountKind::Income | AccountKind::Expense) {
        return invalid("tax labels apply to income and expense categories");
    }
    match label.map(str::trim).filter(|l| !l.is_empty()) {
        None => {
            conn.execute(
                "DELETE FROM category_tax_labels WHERE category_id = ?1",
                [category_id],
            )?;
        }
        Some(l) if l.chars().count() > 80 => {
            return invalid("a label must be at most 80 characters")
        }
        Some(l) => {
            conn.execute(
                "INSERT INTO category_tax_labels (category_id, label) VALUES (?1, ?2) ON CONFLICT(category_id) DO UPDATE SET label = excluded.label",
                params![category_id, l],
            )?;
        }
    }
    Ok(())
}

pub fn list_tax_labels(conn: &Connection) -> Result<Vec<TaxLabelRow>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, a.kind, l.label FROM accounts a LEFT JOIN category_tax_labels l ON l.category_id = a.id
         WHERE a.kind IN ('income','expense') AND a.is_archived = 0 AND a.is_system = 0 ORDER BY a.kind DESC, a.name COLLATE NOCASE",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TaxLabelRow {
                category_id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                label: r.get(3)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

#[derive(Debug, Clone, Serialize)]
pub struct TaxGroup {
    pub label: String,
    pub categories: Vec<(String, Money)>,
    pub total: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaxSummary {
    pub from: String,
    pub to: String,
    pub currency: Currency,
    pub income: Vec<TaxGroup>,
    pub expenses: Vec<TaxGroup>,
    /// Categories with activity that have no tax label yet.
    pub unlabeled: Vec<(AccountId, String, String, Money)>,
    pub income_total: Money,
    pub expenses_total: Money,
    pub net: Money,
    pub missing_rates: Vec<String>,
    pub basis: String,
}

pub fn tax_summary(
    conn: &Connection,
    reporting: Currency,
    from: &str,
    to: &str,
) -> Result<TaxSummary> {
    let p = profit_and_loss(conn, reporting, from, to)?;
    let group = |lines: &[PnlLine]| -> Result<Vec<TaxGroup>> {
        let mut m: BTreeMap<String, Vec<(String, i64)>> = BTreeMap::new();
        for l in lines.iter().filter(|l| l.tax_label.is_some()) {
            m.entry(l.tax_label.clone().unwrap_or_default())
                .or_default()
                .push((l.name.clone(), l.total.minor()));
        }
        Ok(m.into_iter()
            .map(|(label, cats)| {
                let total = cats.iter().map(|c| c.1).sum();
                TaxGroup {
                    label,
                    categories: cats
                        .into_iter()
                        .map(|(n, v)| (n, Money::new(reporting, v)))
                        .collect(),
                    total: Money::new(reporting, total),
                }
            })
            .collect())
    };
    let mut unlabeled = vec![];
    for (kind, ls) in [("income", &p.income), ("expense", &p.expenses)] {
        for l in ls
            .iter()
            .filter(|l| l.tax_label.is_none() && l.total.minor() != 0)
        {
            unlabeled.push((l.category_id, l.name.clone(), kind.to_string(), l.total));
        }
    }
    let labelled = |ls: &[PnlLine]| {
        ls.iter()
            .filter(|l| l.tax_label.is_some())
            .map(|l| l.total.minor())
            .sum::<i64>()
    };
    let (it, et) = (labelled(&p.income), labelled(&p.expenses));
    Ok(TaxSummary {
        from: p.from.clone(),
        to: p.to.clone(),
        currency: reporting,
        income: group(&p.income)?,
        expenses: group(&p.expenses)?,
        unlabeled,
        income_total: Money::new(reporting, it),
        expenses_total: Money::new(reporting, et),
        net: Money::new(reporting, it - et),
        missing_rates: p.missing_rates,
        basis: BASIS.into(),
    })
}

// ------------------------------------------------------------------ overview

#[derive(Debug, Clone, Serialize)]
pub struct TopClient {
    pub client_id: i64,
    pub name: String,
    pub invoiced: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub fiscal_year: FiscalYear,
    pub currency: Currency,
    pub ytd_income: Money,
    pub ytd_expenses: Money,
    pub ytd_profit: Money,
    pub month_income: Money,
    pub month_expenses: Money,
    pub month_profit: Money,
    /// What clients still owe, per currency.
    pub receivable: Vec<Money>,
    pub overdue: Vec<Money>,
    pub overdue_count: i64,
    pub open_count: i64,
    pub draft_count: i64,
    pub sales_tax_payable: Vec<Money>,
    pub top_clients: Vec<TopClient>,
    pub missing_rates: Vec<String>,
}

pub fn overview(conn: &Connection, reporting: Currency, today: &str) -> Result<Overview> {
    let today = check_date(today)?;
    let fy = fiscal_year(conn, &today)?;
    let ytd = profit_and_loss(conn, reporting, &fy.from, &today)?;
    let (mf, _) = month_range(today.get(..7).unwrap_or_default())?;
    let month = profit_and_loss(conn, reporting, &mf, &today)?;
    let mut missing = ytd.missing_rates.clone();
    let invs = invoicing::list(conn, &ListFilter::default(), &today)?;
    let (mut rec, mut over): (BTreeMap<Currency, i64>, BTreeMap<Currency, i64>) =
        Default::default();
    let (mut overdue_count, mut open_count, mut draft_count) = (0, 0, 0);
    let mut clients: BTreeMap<(i64, String), i64> = BTreeMap::new();
    for i in &invs {
        match i.status.as_str() {
            "draft" => draft_count += 1,
            "unpaid" | "partial" => {
                open_count += 1;
                *rec.entry(i.currency).or_default() += i.balance.minor();
                if i.overdue {
                    overdue_count += 1;
                    *over.entry(i.currency).or_default() += i.balance.minor();
                }
            }
            _ => {}
        }
        if matches!(i.status.as_str(), "unpaid" | "partial" | "paid")
            && i.issue_date.as_str() >= fy.from.as_str()
            && i.issue_date.as_str() <= today.as_str()
        {
            let v = if i.currency == reporting {
                Some(i.total.minor())
            } else {
                rates::convert(conn, i.total, reporting, &today, POLICY)?.map(|m| m.minor())
            };
            match v {
                Some(v) => {
                    *clients
                        .entry((i.client_id, i.client_name.clone()))
                        .or_default() += v
                }
                None => {
                    let pair = format!("{}->{reporting}", i.currency);
                    if !missing.contains(&pair) {
                        missing.push(pair);
                    }
                }
            }
        }
    }
    let mut top: Vec<TopClient> = clients
        .into_iter()
        .map(|((id, name), v)| TopClient {
            client_id: id,
            name,
            invoiced: Money::new(reporting, v),
        })
        .collect();
    top.sort_by(|a, b| {
        b.invoiced
            .minor()
            .cmp(&a.invoiced.minor())
            .then(a.name.cmp(&b.name))
    });
    top.truncate(5);
    let tax = sales_tax_summary(conn, &fy.from, &today, &today)?;
    Ok(Overview {
        currency: reporting,
        ytd_income: ytd.income_total,
        ytd_expenses: ytd.expenses_total,
        ytd_profit: ytd.net_total,
        month_income: month.income_total,
        month_expenses: month.expenses_total,
        month_profit: month.net_total,
        receivable: rec.into_iter().map(|(c, v)| Money::new(c, v)).collect(),
        overdue: over.into_iter().map(|(c, v)| Money::new(c, v)).collect(),
        overdue_count,
        open_count,
        draft_count,
        sales_tax_payable: tax.payable,
        top_clients: top,
        missing_rates: missing,
        fiscal_year: fy,
    })
}
