//! Reproducible reports. Every report carries metadata (range, reporting currency, filters, valuation
//! date, basis, generation time, known gaps) and is computed only from ledger postings, so totals
//! always agree with the dashboard and the register.
//!
//! Basis: postings as dated (cash/transaction basis). Flows are valued at the rate in effect at the end
//! of the report range (or at each month's end for month-by-month reports); a missing rate excludes
//! the affected amounts and is listed in `meta.missing_data`.

use crate::balances::{account_balances, monthly_series};
use crate::budget::{planner, Conv};
use crate::dateutil::*;
use crate::error::{invalid, LedgerError, Result};
use crate::types::*;
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money};
use rusqlite::{types::Value, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const KINDS: &[(&str, &str)] = &[
    ("income_expense", "Income and expenses"),
    ("spending_by_category", "Spending by category"),
    ("spending_by_payee", "Spending by payee"),
    ("monthly_spending", "Monthly spending by category"),
    ("cash_flow", "Cash flow by month"),
    ("account_balances", "Account balances"),
    ("net_worth", "Net worth by month"),
    ("budget_vs_actual", "Budget versus actual"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Filters {
    #[serde(default)]
    pub accounts: Vec<AccountId>,
    #[serde(default)]
    pub categories: Vec<AccountId>,
    #[serde(default)]
    pub payees: Vec<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub classification: Option<String>,
    pub status: Option<Status>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportRequest {
    pub kind: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub filters: Filters,
    pub budget_id: Option<i64>,
    pub period_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t", content = "v", rename_all = "snake_case")]
pub enum Cell {
    Text(String),
    Money(Money),
    Pct(String),
    Int(i64),
    Empty,
}

#[derive(Debug, Clone, Serialize)]
pub struct Column {
    pub key: String,
    pub label: String,
    pub numeric: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Drill {
    pub category_id: Option<AccountId>,
    /// 0 = entries without a payee
    pub payee_id: Option<i64>,
    pub month: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub drill: Option<Drill>,
    pub emphasis: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Meta {
    pub kind: String,
    pub title: String,
    pub from: String,
    pub to: String,
    pub reporting_currency: String,
    pub valuation_date: String,
    pub basis: String,
    pub filters: Filters,
    pub generated_at: String,
    pub missing_data: Vec<String>,
    pub budget: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub meta: Meta,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

struct Flow {
    account: AccountId,
    month: String,
    payee: Option<i64>,
    currency: Currency,
    sum: i64,
}

fn id_list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// WHERE fragments + params shared by the report and drill-down queries.
fn filter_sql(f: &Filters, params: &mut Vec<Value>) -> Result<String> {
    let mut sql = String::new();
    if let Some(c) = &f.classification {
        if !["personal", "business"].contains(&c.as_str()) {
            return invalid("classification must be personal or business");
        }
        params.push(Value::Text(c.clone()));
        sql += &format!(" AND e.classification = ?{}", params.len());
    }
    if !f.accounts.is_empty() {
        sql += &format!(" AND EXISTS (SELECT 1 FROM postings x WHERE x.entry_id = e.id AND x.account_id IN ({}))", id_list(&f.accounts));
    }
    if !f.categories.is_empty() {
        sql += &format!(" AND p.account_id IN ({})", id_list(&f.categories));
    }
    if !f.payees.is_empty() {
        sql += &format!(" AND e.payee_id IN ({})", id_list(&f.payees));
    }
    if !f.tags.is_empty() {
        let mut ph = vec![];
        for t in &f.tags {
            params.push(Value::Text(t.clone()));
            ph.push(format!("?{}", params.len()));
        }
        sql += &format!(" AND EXISTS (SELECT 1 FROM transaction_tags tt JOIN tags t ON t.id = tt.tag_id WHERE tt.entry_id = e.id AND t.name IN ({}))", ph.join(","));
    }
    if let Some(s) = f.status {
        params.push(Value::Text(s.as_str().into()));
        sql += &format!(" AND EXISTS (SELECT 1 FROM postings x JOIN accounts xa ON xa.id = x.account_id WHERE x.entry_id = e.id AND xa.kind IN ('asset','liability') AND x.status = ?{})", params.len());
    }
    Ok(sql)
}

fn flows(conn: &Connection, req: &ReportRequest) -> Result<Vec<Flow>> {
    let mut params = vec![Value::Text(req.from.clone()), Value::Text(req.to.clone())];
    let filt = filter_sql(&req.filters, &mut params)?;
    let sql = format!(
        "SELECT p.account_id, substr(p.entry_date, 1, 7), e.payee_id, p.currency, SUM(p.amount_minor)
         FROM postings p JOIN accounts a ON a.id = p.account_id JOIN journal_entries e ON e.id = p.entry_id
         WHERE a.kind IN ('income','expense') AND p.entry_date BETWEEN ?1 AND ?2 {filt} GROUP BY 1, 2, 3, 4"
    );
    let mut stmt = conn.prepare(&sql)?;
    let raw: Vec<(i64, String, Option<i64>, String, i64)> = stmt
        .query_map(rusqlite::params_from_iter(params.iter()), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(account, month, payee, c, sum)| {
            Ok(Flow {
                account,
                month,
                payee,
                currency: Currency::new(&c)?,
                sum,
            })
        })
        .collect()
}

struct Cat {
    name: String,
    kind: AccountKind,
}

fn cats(conn: &Connection) -> Result<BTreeMap<AccountId, Cat>> {
    let mut stmt =
        conn.prepare("SELECT id, name, kind FROM accounts WHERE kind IN ('income','expense')")?;
    let rows: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    rows.into_iter()
        .map(|(id, name, k)| {
            Ok((
                id,
                Cat {
                    name,
                    kind: AccountKind::parse(&k)?,
                },
            ))
        })
        .collect()
}

fn natural(kind: AccountKind, sum: i64) -> i64 {
    if kind == AccountKind::Income {
        -sum
    } else {
        sum
    }
}

fn text(s: impl Into<String>) -> Cell {
    Cell::Text(s.into())
}
fn col(key: &str, label: &str, numeric: bool) -> Column {
    Column {
        key: key.into(),
        label: label.into(),
        numeric,
    }
}
fn pct(part: i64, whole: i64) -> Cell {
    if whole > 0 {
        Cell::Pct(
            (Decimal::from(part) * Decimal::from(100) / Decimal::from(whole))
                .round_dp(1)
                .to_string(),
        )
    } else {
        Cell::Empty
    }
}

pub fn title_of(kind: &str) -> Option<&'static str> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, t)| *t)
}

pub fn run(conn: &Connection, req: &ReportRequest, reporting: Currency) -> Result<Report> {
    let (from, to) = (check_date(&req.from)?, check_date(&req.to)?);
    if from > to {
        return invalid("the report start date is after its end date");
    }
    let title = title_of(&req.kind)
        .ok_or_else(|| LedgerError::Validation(format!("unknown report {:?}", req.kind)))?;
    let req = ReportRequest {
        from: from.clone(),
        to: to.clone(),
        ..req.clone()
    };
    let z = |m: i64| Money::new(reporting, m);
    let mut conv = Conv::new(conn, reporting);
    let catmap = cats(conn)?;
    let mut budget_name = None;
    let mut extra_missing: Vec<String> = vec![];
    let basis =
        "Transactions as dated (cash basis); not a statutory financial statement".to_string();
    let (columns, rows): (Vec<Column>, Vec<Row>) = match req.kind.as_str() {
        "income_expense" | "spending_by_category" => {
            let mut per: BTreeMap<AccountId, i64> = BTreeMap::new();
            for f in flows(conn, &req)? {
                let Some(c) = catmap.get(&f.account) else {
                    continue;
                };
                if req.kind == "spending_by_category" && c.kind != AccountKind::Expense {
                    continue;
                }
                if let Some(v) = conv.minor(natural(c.kind, f.sum), f.currency, &to)? {
                    *per.entry(f.account).or_default() += v;
                }
            }
            let mut rows = vec![];
            let mk = |id: AccountId, v: i64, with_kind: bool, total: i64| {
                let c = catmap.get(&id);
                let mut cells = vec![text(c.map(|c| c.name.clone()).unwrap_or_default())];
                if with_kind {
                    cells.push(text(c.map(|c| c.kind.as_str()).unwrap_or("")));
                    cells.push(Cell::Money(z(v)));
                } else {
                    cells.push(Cell::Money(z(v)));
                    cells.push(pct(v, total));
                }
                Row {
                    cells,
                    drill: Some(Drill {
                        category_id: Some(id),
                        ..Drill::default()
                    }),
                    emphasis: false,
                }
            };
            if req.kind == "income_expense" {
                let sum_kind = |k: AccountKind| {
                    per.iter()
                        .filter(|(id, _)| catmap.get(id).is_some_and(|c| c.kind == k))
                        .map(|(_, v)| *v)
                        .sum::<i64>()
                };
                let (inc, exp) = (
                    sum_kind(AccountKind::Income),
                    sum_kind(AccountKind::Expense),
                );
                for kind in [AccountKind::Income, AccountKind::Expense] {
                    let mut part: Vec<(AccountId, i64)> = per
                        .iter()
                        .filter(|(id, v)| {
                            **v != 0 && catmap.get(id).is_some_and(|c| c.kind == kind)
                        })
                        .map(|(a, b)| (*a, *b))
                        .collect();
                    part.sort_by_key(|x| std::cmp::Reverse(x.1));
                    rows.extend(part.into_iter().map(|(id, v)| mk(id, v, true, 0)));
                    let tot = if kind == AccountKind::Income {
                        inc
                    } else {
                        exp
                    };
                    rows.push(Row {
                        cells: vec![
                            text(if kind == AccountKind::Income {
                                "Total income"
                            } else {
                                "Total expenses"
                            }),
                            Cell::Empty,
                            Cell::Money(z(tot)),
                        ],
                        drill: None,
                        emphasis: true,
                    });
                }
                rows.push(Row {
                    cells: vec![
                        text("Net (income − expenses)"),
                        Cell::Empty,
                        Cell::Money(z(inc - exp)),
                    ],
                    drill: None,
                    emphasis: true,
                });
                (
                    vec![
                        col("category", "Category", false),
                        col("kind", "Kind", false),
                        col("amount", &format!("Amount ({reporting})"), true),
                    ],
                    rows,
                )
            } else {
                let total: i64 = per.values().sum();
                let mut part: Vec<(AccountId, i64)> = per
                    .iter()
                    .filter(|(_, v)| **v != 0)
                    .map(|(a, b)| (*a, *b))
                    .collect();
                part.sort_by_key(|x| std::cmp::Reverse(x.1));
                rows.extend(part.into_iter().map(|(id, v)| mk(id, v, false, total)));
                rows.push(Row {
                    cells: vec![text("Total"), Cell::Money(z(total)), Cell::Empty],
                    drill: None,
                    emphasis: true,
                });
                (
                    vec![
                        col("category", "Category", false),
                        col("amount", &format!("Amount ({reporting})"), true),
                        col("share", "Share", true),
                    ],
                    rows,
                )
            }
        }
        "spending_by_payee" => {
            let mut per: BTreeMap<i64, i64> = BTreeMap::new();
            for f in flows(conn, &req)? {
                let Some(c) = catmap.get(&f.account) else {
                    continue;
                };
                if c.kind != AccountKind::Expense {
                    continue;
                }
                if let Some(v) = conv.minor(f.sum, f.currency, &to)? {
                    *per.entry(f.payee.unwrap_or(0)).or_default() += v;
                }
            }
            let names: BTreeMap<i64, String> = {
                let mut s = conn.prepare("SELECT id, name FROM payees")?;
                let v = s
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<std::result::Result<_, _>>()?;
                v
            };
            let total: i64 = per.values().sum();
            let mut part: Vec<(i64, i64)> = per.into_iter().filter(|(_, v)| *v != 0).collect();
            part.sort_by_key(|x| std::cmp::Reverse(x.1));
            let mut rows: Vec<Row> = part
                .into_iter()
                .map(|(pid, v)| Row {
                    cells: vec![
                        text(
                            names
                                .get(&pid)
                                .cloned()
                                .unwrap_or_else(|| "(no payee)".into()),
                        ),
                        Cell::Money(z(v)),
                        pct(v, total),
                    ],
                    drill: Some(Drill {
                        payee_id: Some(pid),
                        ..Drill::default()
                    }),
                    emphasis: false,
                })
                .collect();
            rows.push(Row {
                cells: vec![text("Total"), Cell::Money(z(total)), Cell::Empty],
                drill: None,
                emphasis: true,
            });
            (
                vec![
                    col("payee", "Payee", false),
                    col("amount", &format!("Amount ({reporting})"), true),
                    col("share", "Share", true),
                ],
                rows,
            )
        }
        "monthly_spending" | "cash_flow" => {
            let months = ym_range(&from[..7], &to[..7])?;
            if months.len() > 36 {
                return invalid("monthly reports cover at most 36 months");
            }
            let mut grid: BTreeMap<(AccountId, String), i64> = BTreeMap::new();
            let mut inc: BTreeMap<String, i64> = BTreeMap::new();
            let mut exp: BTreeMap<String, i64> = BTreeMap::new();
            for f in flows(conn, &req)? {
                let Some(c) = catmap.get(&f.account) else {
                    continue;
                };
                let Some(v) = conv.minor(
                    natural(c.kind, f.sum),
                    f.currency,
                    &month_range(&f.month)?.1,
                )?
                else {
                    continue;
                };
                if c.kind == AccountKind::Expense {
                    *grid.entry((f.account, f.month.clone())).or_default() += v;
                    *exp.entry(f.month).or_default() += v;
                } else {
                    *inc.entry(f.month).or_default() += v;
                }
            }
            if req.kind == "cash_flow" {
                let rows = months
                    .iter()
                    .map(|m| {
                        let (i, e) = (
                            inc.get(m).copied().unwrap_or(0),
                            exp.get(m).copied().unwrap_or(0),
                        );
                        Row {
                            cells: vec![
                                text(m.clone()),
                                Cell::Money(z(i)),
                                Cell::Money(z(e)),
                                Cell::Money(z(i - e)),
                            ],
                            drill: Some(Drill {
                                month: Some(m.clone()),
                                ..Drill::default()
                            }),
                            emphasis: false,
                        }
                    })
                    .chain(std::iter::once({
                        let (i, e) = (inc.values().sum::<i64>(), exp.values().sum::<i64>());
                        Row {
                            cells: vec![
                                text("Total"),
                                Cell::Money(z(i)),
                                Cell::Money(z(e)),
                                Cell::Money(z(i - e)),
                            ],
                            drill: None,
                            emphasis: true,
                        }
                    }))
                    .collect();
                (
                    vec![
                        col("month", "Month", false),
                        col("income", "Income", true),
                        col("expenses", "Expenses", true),
                        col("net", "Net", true),
                    ],
                    rows,
                )
            } else {
                let ids: BTreeSet<AccountId> = grid.keys().map(|(a, _)| *a).collect();
                let mut order: Vec<AccountId> = ids.into_iter().collect();
                order.sort_by_key(|id| {
                    std::cmp::Reverse(
                        grid.iter()
                            .filter(|((a, _), _)| a == id)
                            .map(|(_, v)| *v)
                            .sum::<i64>(),
                    )
                });
                let mut columns = vec![col("category", "Category", false)];
                columns.extend(months.iter().map(|m| col(m, m, true)));
                columns.push(col("total", "Total", true));
                let mut rows: Vec<Row> = order
                    .iter()
                    .map(|id| {
                        let mut cells = vec![text(
                            catmap.get(id).map(|c| c.name.clone()).unwrap_or_default(),
                        )];
                        let mut tot = 0;
                        for m in &months {
                            let v = grid.get(&(*id, m.clone())).copied().unwrap_or(0);
                            tot += v;
                            cells.push(Cell::Money(z(v)));
                        }
                        cells.push(Cell::Money(z(tot)));
                        Row {
                            cells,
                            drill: Some(Drill {
                                category_id: Some(*id),
                                ..Drill::default()
                            }),
                            emphasis: false,
                        }
                    })
                    .collect();
                let mut cells = vec![text("Total")];
                cells.extend(
                    months
                        .iter()
                        .map(|m| Cell::Money(z(exp.get(m).copied().unwrap_or(0)))),
                );
                cells.push(Cell::Money(z(exp.values().sum())));
                rows.push(Row {
                    cells,
                    drill: None,
                    emphasis: true,
                });
                (columns, rows)
            }
        }
        "account_balances" => {
            let accts: BTreeMap<i64, (String, String, String)> = {
                let mut s = conn.prepare("SELECT id, name, kind, subtype FROM accounts WHERE kind IN ('asset','liability')")?;
                let v = s
                    .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?
                    .collect::<std::result::Result<_, _>>()?;
                v
            };
            let (mut rows, mut net) = (vec![], 0i64);
            for b in account_balances(conn, Some(&to))? {
                if !req.filters.accounts.is_empty() && !req.filters.accounts.contains(&b.account_id)
                {
                    continue;
                }
                let Some((name, kind, subtype)) = accts.get(&b.account_id) else {
                    continue;
                };
                let shown = b.owed.unwrap_or(b.ledger);
                let value = conv.minor(b.ledger.minor(), b.currency, &to)?;
                net += value.unwrap_or(0);
                rows.push(Row {
                    cells: vec![
                        text(name.clone()),
                        text(format!("{kind} · {subtype}")),
                        text(b.currency.code()),
                        Cell::Money(shown),
                        value.map(|v| Cell::Money(z(v))).unwrap_or(Cell::Empty),
                    ],
                    drill: None,
                    emphasis: false,
                });
            }
            rows.push(Row {
                cells: vec![
                    text("Net worth (assets − liabilities)"),
                    Cell::Empty,
                    Cell::Empty,
                    Cell::Empty,
                    Cell::Money(z(net)),
                ],
                drill: None,
                emphasis: true,
            });
            if !req.filters.categories.is_empty()
                || !req.filters.payees.is_empty()
                || !req.filters.tags.is_empty()
            {
                extra_missing.push(
                    "Category, payee and tag filters do not apply to account balances.".into(),
                );
            }
            (
                vec![
                    col("account", "Account", false),
                    col("type", "Type", false),
                    col("currency", "Currency", false),
                    col("balance", "Balance (liabilities: amount owed)", true),
                    col("value", &format!("Net worth value ({reporting})"), true),
                ],
                rows,
            )
        }
        "net_worth" => {
            let months = ym_range(&from[..7], &to[..7])?;
            if months.len() > 60 {
                return invalid("the net worth report covers at most 60 months");
            }
            let series = monthly_series(
                conn,
                reporting,
                &to,
                u32::try_from(months.len()).unwrap_or(1),
            )?;
            let mut prev: Option<i64> = None;
            let rows = series
                .into_iter()
                .map(|p| {
                    let nw = p.net_worth.map(|m| m.minor());
                    let change = match (nw, prev) {
                        (Some(a), Some(b)) => Cell::Money(z(a - b)),
                        _ => Cell::Empty,
                    };
                    prev = nw.or(prev);
                    if nw.is_none() {
                        extra_missing.push(format!(
                            "{}: net worth omitted (missing exchange rate)",
                            p.month
                        ));
                    }
                    Row {
                        cells: vec![
                            text(p.month),
                            nw.map(|v| Cell::Money(z(v))).unwrap_or(Cell::Empty),
                            change,
                        ],
                        drill: None,
                        emphasis: false,
                    }
                })
                .collect();
            extra_missing.push("Filters do not apply to the net worth report.".into());
            (
                vec![
                    col("month", "Month-end", false),
                    col("net_worth", &format!("Net worth ({reporting})"), true),
                    col("change", "Change", true),
                ],
                rows,
            )
        }
        "budget_vs_actual" => {
            let (Some(bid), Some(key)) = (req.budget_id, req.period_key.as_deref()) else {
                return invalid("choose a budget and period");
            };
            let p = planner(conn, bid, key, &to)?;
            budget_name = Some(format!("{} ({}, {})", p.budget.name, p.budget.method, key));
            extra_missing.extend(p.missing_rates.iter().map(|r| format!("No rate for {r}")));
            let pb = p.budget.currency;
            let rows: Vec<Row> = p
                .rows
                .iter()
                .map(|r| Row {
                    cells: vec![
                        text(r.name.clone()),
                        Cell::Money(r.planned),
                        Cell::Money(r.actual),
                        Cell::Money(r.remaining),
                        r.pct_used
                            .map(|d| Cell::Pct(d.to_string()))
                            .unwrap_or(Cell::Empty),
                        text(r.status.clone()),
                    ],
                    drill: Some(Drill {
                        category_id: Some(r.category_id),
                        ..Drill::default()
                    }),
                    emphasis: false,
                })
                .collect();
            (
                vec![
                    col("category", "Category", false),
                    col("planned", &format!("Planned ({pb})"), true),
                    col("actual", "Actual", true),
                    col("remaining", "Remaining", true),
                    col("used", "% used", true),
                    col("status", "Status", false),
                ],
                rows,
            )
        }
        other => return invalid(format!("unknown report {other:?}")),
    };
    let mut missing_data: Vec<String> = conv
        .missing
        .iter()
        .map(|m| format!("No exchange rate for {m}: affected amounts are excluded."))
        .collect();
    missing_data.extend(extra_missing);
    Ok(Report {
        meta: Meta {
            kind: req.kind.clone(),
            title: title.into(),
            from,
            to: to.clone(),
            reporting_currency: reporting.code().into(),
            valuation_date: to,
            basis,
            filters: req.filters.clone(),
            generated_at: now_rfc3339(),
            missing_data,
            budget: budget_name,
        },
        columns,
        rows,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct DrillRow {
    pub entry_id: EntryId,
    pub date: String,
    pub payee: Option<String>,
    pub memo: String,
    pub account: String,
    pub category: String,
    /// natural sign in the posting's own currency (expenses positive, income positive)
    pub amount: Money,
}

/// The individual transactions behind a report row (same filters, same range).
pub fn drilldown(conn: &Connection, req: &ReportRequest, drill: &Drill) -> Result<Vec<DrillRow>> {
    let (from, to) = (check_date(&req.from)?, check_date(&req.to)?);
    let mut params = vec![Value::Text(from), Value::Text(to)];
    let mut filt = filter_sql(&req.filters, &mut params)?;
    if let Some(c) = drill.category_id {
        filt += &format!(" AND p.account_id = {c}");
    }
    match drill.payee_id {
        Some(0) => filt += " AND e.payee_id IS NULL",
        Some(p) => filt += &format!(" AND e.payee_id = {p}"),
        None => {}
    }
    if let Some(m) = &drill.month {
        let (f, t) = month_range(m)?;
        params.push(Value::Text(f));
        params.push(Value::Text(t));
        filt += &format!(
            " AND p.entry_date BETWEEN ?{} AND ?{}",
            params.len() - 1,
            params.len()
        );
    }
    if req.kind == "spending_by_category"
        || req.kind == "spending_by_payee"
        || req.kind == "monthly_spending"
    {
        filt += " AND a.kind = 'expense'";
    }
    let sql = format!(
        "SELECT e.id, p.entry_date, py.name, e.memo, a.name, a.kind, p.amount_minor, p.currency,
                (SELECT ra.name FROM postings rp JOIN accounts ra ON ra.id = rp.account_id WHERE rp.entry_id = e.id AND ra.kind IN ('asset','liability') ORDER BY rp.position, rp.id LIMIT 1)
         FROM postings p JOIN accounts a ON a.id = p.account_id JOIN journal_entries e ON e.id = p.entry_id LEFT JOIN payees py ON py.id = e.payee_id
         WHERE a.kind IN ('income','expense') AND p.entry_date BETWEEN ?1 AND ?2 {filt}
         ORDER BY p.entry_date DESC, e.id DESC LIMIT 2000"
    );
    let mut stmt = conn.prepare(&sql)?;
    type Raw = (
        i64,
        String,
        Option<String>,
        String,
        String,
        String,
        i64,
        String,
        Option<String>,
    );
    let raw: Vec<Raw> = stmt
        .query_map(rusqlite::params_from_iter(params.iter()), |r| {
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
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, date, payee, memo, cat, kind, amt, cur, acct)| {
            Ok(DrillRow {
                entry_id: id,
                date,
                payee,
                memo,
                account: acct.unwrap_or_default(),
                category: cat,
                amount: Money::new(
                    Currency::new(&cur)?,
                    natural(AccountKind::parse(&kind)?, amt),
                ),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ exports

pub(crate) fn csv_text(s: &str) -> String {
    // Neutralise spreadsheet formula injection: a leading = + - @ tab or CR makes Excel/Calc evaluate the cell.
    let safe = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if safe.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn cell_plain(c: &Cell) -> String {
    match c {
        Cell::Text(t) => t.clone(),
        Cell::Money(m) => crate::reports::decimal_of(*m),
        Cell::Pct(p) => format!("{p}%"),
        Cell::Int(i) => i.to_string(),
        Cell::Empty => String::new(),
    }
}

pub(crate) fn decimal_of(m: Money) -> String {
    m.to_decimal().to_string()
}

/// One CSV cell. Only *text* is formula-sanitised; numbers stay raw so negatives keep their sign.
fn csv_cell(c: &Cell) -> String {
    match c {
        Cell::Text(t) => csv_text(t),
        other => cell_plain(other),
    }
}

pub fn to_csv(r: &Report) -> String {
    let m = &r.meta;
    let mut out = String::new();
    let mut line = |cells: Vec<String>| {
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    };
    let kv = |k: &str, v: &str| vec![csv_text(k), csv_text(v)];
    line(kv("Report", &m.title));
    line(kv("Date range", &format!("{} to {}", m.from, m.to)));
    line(kv("Reporting currency", &m.reporting_currency));
    line(kv("Valuation date", &m.valuation_date));
    line(kv("Basis", &m.basis));
    line(kv(
        "Filters",
        &serde_json::to_string(&m.filters).unwrap_or_default(),
    ));
    if let Some(b) = &m.budget {
        line(kv("Budget", b));
    }
    line(kv("Generated", &m.generated_at));
    for d in &m.missing_data {
        line(kv("Known gap", d));
    }
    line(vec![]);
    line(r.columns.iter().map(|c| csv_text(&c.label)).collect());
    for row in &r.rows {
        line(row.cells.iter().map(csv_cell).collect());
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Self-contained, printable HTML (no scripts, no external resources). All text is escaped.
pub fn to_html(r: &Report) -> String {
    let m = &r.meta;
    let mut h = String::new();
    h.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">");
    h.push_str(&format!("<title>{}</title><style>body{{font:14px system-ui,sans-serif;margin:2rem;color:#0f172a}}table{{border-collapse:collapse;width:100%}}th,td{{padding:.35rem .6rem;border-bottom:1px solid #e2e8f0;text-align:left}}th.n,td.n{{text-align:right;font-variant-numeric:tabular-nums}}tr.e td{{font-weight:600;background:#f1f5f9}}dl{{display:grid;grid-template-columns:max-content 1fr;gap:.2rem 1rem;color:#475569}}@media print{{body{{margin:.5in}}}}</style></head><body>", esc(&m.title)));
    h.push_str(&format!("<h1>{}</h1><dl>", esc(&m.title)));
    let mut kv = |k: &str, v: &str| h.push_str(&format!("<dt>{}</dt><dd>{}</dd>", esc(k), esc(v)));
    kv("Date range", &format!("{} to {}", m.from, m.to));
    kv("Reporting currency", &m.reporting_currency);
    kv("Valuation date", &m.valuation_date);
    kv("Basis", &m.basis);
    if let Some(b) = &m.budget {
        kv("Budget", b);
    }
    kv("Generated", &m.generated_at);
    for d in &m.missing_data {
        kv("Known gap", d);
    }
    h.push_str("</dl><table><thead><tr>");
    for c in &r.columns {
        h.push_str(&format!(
            "<th class=\"{}\">{}</th>",
            if c.numeric { "n" } else { "" },
            esc(&c.label)
        ));
    }
    h.push_str("</tr></thead><tbody>");
    for row in &r.rows {
        h.push_str(if row.emphasis {
            "<tr class=\"e\">"
        } else {
            "<tr>"
        });
        for (i, c) in row.cells.iter().enumerate() {
            let numeric = r.columns.get(i).is_some_and(|c| c.numeric);
            let txt = match c {
                Cell::Money(m) => format!("{} {}", m.to_decimal(), m.currency()),
                other => cell_plain(other),
            };
            h.push_str(&format!(
                "<td class=\"{}\">{}</td>",
                if numeric { "n" } else { "" },
                esc(&txt)
            ));
        }
        h.push_str("</tr>");
    }
    h.push_str("</tbody></table></body></html>");
    h
}

// ------------------------------------------------------------ saved configs

#[derive(Debug, Clone, Serialize)]
pub struct SavedReport {
    pub id: i64,
    pub name: String,
    pub request: ReportRequest,
}

pub fn save_report(conn: &Connection, name: &str, req: &ReportRequest) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("name must be 1-120 characters");
    }
    title_of(&req.kind).ok_or_else(|| LedgerError::Validation("unknown report".into()))?;
    let json = serde_json::to_string(req).map_err(|e| LedgerError::Validation(e.to_string()))?;
    conn.execute(
        "INSERT INTO saved_reports (name, request, created_at) VALUES (?1,?2,?3) ON CONFLICT(name) DO UPDATE SET request = excluded.request",
        (name, json, now_rfc3339()),
    )?;
    Ok(conn.query_row(
        "SELECT id FROM saved_reports WHERE name = ?1",
        [name],
        |r| r.get(0),
    )?)
}

pub fn list_saved(conn: &Connection) -> Result<Vec<SavedReport>> {
    let mut stmt =
        conn.prepare("SELECT id, name, request FROM saved_reports ORDER BY lower(name)")?;
    let raw: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(raw
        .into_iter()
        .filter_map(|(id, name, j)| {
            serde_json::from_str(&j)
                .ok()
                .map(|request| SavedReport { id, name, request })
        })
        .collect())
}

pub fn delete_saved(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM saved_reports WHERE id = ?1", [id])?;
    Ok(())
}
