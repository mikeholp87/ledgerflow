//! Accountant export: everything an accountant needs for a period, in one workbook, plus a
//! general-ledger CSV. Business-classified entries only. Text is written as strings (never
//! formulas) and CSV text cells are neutralised against spreadsheet formula injection.

use crate::business::{get_profile, list_clients};
use crate::business_reports::{
    profit_and_loss, receivables_aging, sales_tax_summary, tax_summary, BASIS,
};
use crate::error::{invalid, LedgerError, Result};
use crate::invoicing::{self, ListFilter};
use crate::reports::{csv_text, Cell};
use crate::types::*;
use crate::xlsx::{exact_f64, money_format, put_text, xe};
use finance_core::{Currency, Money};
use rusqlite::Connection;
use rust_xlsxwriter::{Format, Workbook, Worksheet};

const MAX_LEDGER_LINES: usize = 500_000;

struct GlLine {
    date: String,
    entry: i64,
    kind: String,
    payee: String,
    memo: String,
    reference: String,
    account: String,
    account_kind: String,
    amount: Money,
    status: String,
}

#[allow(clippy::type_complexity)]
fn ledger_lines(conn: &Connection, from: &str, to: &str) -> Result<Vec<GlLine>> {
    let mut stmt = conn.prepare(
        "SELECT e.entry_date, e.id, e.kind, COALESCE(py.name, ''), e.memo, e.reference, a.name, a.kind, p.amount_minor, p.currency, p.status
         FROM postings p JOIN journal_entries e ON e.id = p.entry_id JOIN accounts a ON a.id = p.account_id
           LEFT JOIN payees py ON py.id = e.payee_id
         WHERE e.classification = 'business' AND e.entry_date BETWEEN ?1 AND ?2
         ORDER BY e.entry_date, e.id, p.position, p.id LIMIT ?3",
    )?;
    let raw: Vec<(
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
    )> = stmt
        .query_map(
            rusqlite::params![from, to, (MAX_LEDGER_LINES + 1) as i64],
            |r| {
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
                ))
            },
        )?
        .collect::<std::result::Result<_, _>>()?;
    if raw.len() > MAX_LEDGER_LINES {
        return invalid("that period has too many lines to export; choose a shorter one");
    }
    raw.into_iter()
        .map(
            |(
                date,
                entry,
                kind,
                payee,
                memo,
                reference,
                account,
                account_kind,
                amt,
                cur,
                status,
            )| {
                Ok(GlLine {
                    date,
                    entry,
                    kind,
                    payee,
                    memo,
                    reference,
                    account,
                    account_kind,
                    amount: Money::new(Currency::new(&cur)?, amt),
                    status,
                })
            },
        )
        .collect()
}

fn split(m: Money) -> (Money, Money) {
    let z = Money::zero(m.currency());
    if m.minor() >= 0 {
        (m, z)
    } else {
        (z, Money::new(m.currency(), -m.minor()))
    }
}

/// General ledger of business entries as CSV (one row per posting, debit and credit columns).
pub fn general_ledger_csv(conn: &Connection, from: &str, to: &str) -> Result<String> {
    let (from, to) = (check_date(from)?, check_date(to)?);
    let mut out = String::from("Date,Entry,Type,Payee,Memo,Reference,Account,Account type,Debit,Credit,Currency,Status\r\n");
    for l in ledger_lines(conn, &from, &to)? {
        let (d, c) = split(l.amount);
        let num = |m: Money| {
            if m.is_zero() {
                String::new()
            } else {
                m.to_decimal().to_string()
            }
        };
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
            l.date,
            l.entry,
            csv_text(&l.kind),
            csv_text(&l.payee),
            csv_text(&l.memo),
            csv_text(&l.reference),
            csv_text(&l.account),
            csv_text(&l.account_kind),
            num(d),
            num(c),
            l.amount.currency().code(),
            l.status
        ));
    }
    Ok(out)
}

fn write_cell(ws: &mut Worksheet, row: u32, col: u16, c: &Cell, bold: &Format) -> Result<()> {
    match c {
        Cell::Text(t) => put_text(ws, row, col, t, None),
        Cell::Money(m) => match exact_f64(&m.to_decimal().to_string()) {
            Some(n) => ws
                .write_number_with_format(row, col, n, &money_format(m.currency().exponent()))
                .map(|_| ())
                .map_err(xe),
            None => put_text(ws, row, col, &m.to_decimal().to_string(), None),
        },
        Cell::Pct(p) => put_text(ws, row, col, &format!("{p}%"), None),
        Cell::Int(i) => ws.write_number(row, col, *i as f64).map(|_| ()).map_err(xe),
        Cell::Empty => {
            let _ = bold;
            Ok(())
        }
    }
}

fn table(
    wb: &mut Workbook,
    name: &str,
    preface: &[(String, String)],
    headers: &[String],
    rows: &[Vec<Cell>],
) -> Result<()> {
    let ws = wb.add_worksheet();
    ws.set_name(name).map_err(xe)?;
    let bold = Format::new().set_bold();
    let mut r: u32 = 0;
    for (k, v) in preface {
        put_text(ws, r, 0, k, Some(&bold))?;
        put_text(ws, r, 1, v, None)?;
        r += 1;
    }
    if !preface.is_empty() {
        r += 1;
    }
    for (i, h) in headers.iter().enumerate() {
        put_text(ws, r, u16::try_from(i).unwrap_or(0), h, Some(&bold))?;
    }
    r += 1;
    for row in rows {
        for (i, c) in row.iter().enumerate() {
            write_cell(ws, r, u16::try_from(i).unwrap_or(0), c, &bold)?;
        }
        r += 1;
    }
    ws.set_column_width(0, 30).map_err(xe)?;
    for i in 1..headers.len().max(2) {
        ws.set_column_width(u16::try_from(i).unwrap_or(1), 18)
            .map_err(xe)?;
    }
    Ok(())
}

fn t(s: impl Into<String>) -> Cell {
    Cell::Text(s.into())
}

/// Multi-sheet workbook for an accountant covering `from`..`to`.
pub fn workbook(
    conn: &Connection,
    reporting: Currency,
    from: &str,
    to: &str,
    today: &str,
) -> Result<Vec<u8>> {
    let (from, to, today) = (check_date(from)?, check_date(to)?, check_date(today)?);
    let profile = get_profile(conn)?;
    let pnl = profit_and_loss(conn, reporting, &from, &to)?;
    let tax = tax_summary(conn, reporting, &from, &to)?;
    let aging = receivables_aging(conn, &today)?;
    let stax = sales_tax_summary(conn, &from, &to, &today)?;
    let mut wb = Workbook::new();

    // Summary
    let mut pre = vec![
        ("Business".to_string(), profile.legal_name.clone()),
        ("Tax ID".to_string(), profile.tax_id.clone()),
        ("Period".to_string(), format!("{from} to {to}")),
        (
            "Reporting currency".to_string(),
            reporting.code().to_string(),
        ),
        ("Basis".to_string(), BASIS.to_string()),
        ("Generated for date".to_string(), today.clone()),
    ];
    for m in &pnl.missing_rates {
        pre.push((
            "Known gap".to_string(),
            format!("No exchange rate for {m}: affected amounts are excluded"),
        ));
    }
    table(
        &mut wb,
        "Summary",
        &pre,
        &["Measure".to_string(), "Amount".to_string()],
        &[
            vec![t("Total income"), Cell::Money(pnl.income_total)],
            vec![t("Total expenses"), Cell::Money(pnl.expenses_total)],
            vec![t("Net profit"), Cell::Money(pnl.net_total)],
        ],
    )?;

    // Profit and loss
    let mut cols = vec!["Category".to_string(), "Tax label".to_string()];
    cols.extend(pnl.months.iter().cloned());
    cols.push("Total".to_string());
    let line_cells = |name: &str, label: &str, months: &[Money], total: Money| {
        let mut c = vec![t(name), t(label)];
        c.extend(months.iter().map(|m| Cell::Money(*m)));
        c.push(Cell::Money(total));
        c
    };
    let mut rows = vec![vec![t("INCOME")]];
    for l in &pnl.income {
        rows.push(line_cells(
            &l.name,
            l.tax_label.as_deref().unwrap_or(""),
            &l.months,
            l.total,
        ));
    }
    rows.push(line_cells(
        "Total income",
        "",
        &pnl.income_by_month,
        pnl.income_total,
    ));
    rows.push(vec![t("EXPENSES")]);
    for l in &pnl.expenses {
        rows.push(line_cells(
            &l.name,
            l.tax_label.as_deref().unwrap_or(""),
            &l.months,
            l.total,
        ));
    }
    rows.push(line_cells(
        "Total expenses",
        "",
        &pnl.expenses_by_month,
        pnl.expenses_total,
    ));
    rows.push(line_cells(
        "Net profit",
        "",
        &pnl.net_by_month,
        pnl.net_total,
    ));
    table(&mut wb, "Profit and loss", &[], &cols, &rows)?;

    // Tax summary
    let mut rows = vec![];
    for (kind, groups) in [("Income", &tax.income), ("Expense", &tax.expenses)] {
        for g in groups {
            rows.push(vec![
                t(kind),
                t(&g.label),
                t("(total)"),
                Cell::Money(g.total),
            ]);
            for (name, amt) in &g.categories {
                rows.push(vec![t(kind), t(&g.label), t(name), Cell::Money(*amt)]);
            }
        }
    }
    for (_, name, kind, amt) in &tax.unlabeled {
        rows.push(vec![
            t(kind),
            t("(no tax label)"),
            t(name),
            Cell::Money(*amt),
        ]);
    }
    table(
        &mut wb,
        "Tax summary",
        &[],
        &[
            "Type".into(),
            "Tax label".into(),
            "Category".into(),
            "Amount".into(),
        ],
        &rows,
    )?;

    // General ledger
    let lines = ledger_lines(conn, &from, &to)?;
    let rows: Vec<Vec<Cell>> = lines
        .iter()
        .map(|l| {
            let (d, c) = split(l.amount);
            vec![
                t(&l.date),
                Cell::Int(l.entry),
                t(&l.kind),
                t(&l.payee),
                t(&l.memo),
                t(&l.reference),
                t(&l.account),
                t(&l.account_kind),
                Cell::Money(d),
                Cell::Money(c),
                t(l.amount.currency().code()),
                t(&l.status),
            ]
        })
        .collect();
    table(
        &mut wb,
        "General ledger",
        &[],
        &[
            "Date",
            "Entry",
            "Type",
            "Payee",
            "Memo",
            "Reference",
            "Account",
            "Account type",
            "Debit",
            "Credit",
            "Currency",
            "Status",
        ]
        .map(String::from),
        &rows,
    )?;

    // Invoices and payments
    let invs = invoicing::list(
        conn,
        &ListFilter {
            from: Some(from.clone()),
            to: Some(to.clone()),
            ..Default::default()
        },
        &today,
    )?;
    let rows: Vec<Vec<Cell>> = invs
        .iter()
        .filter(|i| i.status != "draft")
        .map(|i| {
            vec![
                t(i.number.clone().unwrap_or_default()),
                t(&i.client_name),
                t(&i.issue_date),
                t(&i.due_date),
                t(&i.status),
                t(i.currency.code()),
                Cell::Money(i.total),
                Cell::Money(i.paid),
                Cell::Money(i.balance),
            ]
        })
        .collect();
    table(
        &mut wb,
        "Invoices",
        &[],
        &[
            "Number", "Client", "Issued", "Due", "Status", "Currency", "Total", "Paid", "Balance",
        ]
        .map(String::from),
        &rows,
    )?;
    let mut prow = vec![];
    for i in invs.iter().filter(|i| i.status != "draft") {
        let d = invoicing::get(conn, i.id, &today)?;
        for p in d.payments {
            prow.push(vec![
                t(i.number.clone().unwrap_or_default()),
                t(&i.client_name),
                t(&p.date),
                Cell::Money(p.amount),
                Cell::Money(p.fee),
                t(&p.account_name),
                t(if p.voided { "voided" } else { "" }),
            ]);
        }
    }
    table(
        &mut wb,
        "Invoice payments",
        &[],
        &[
            "Invoice",
            "Client",
            "Date",
            "Amount",
            "Fee",
            "Received in",
            "Note",
        ]
        .map(String::from),
        &prow,
    )?;

    // Aging and sales tax
    let rows: Vec<Vec<Cell>> = aging
        .rows
        .iter()
        .chain(aging.totals.iter())
        .map(|a| {
            vec![
                t(&a.client_name),
                t(a.currency.code()),
                Cell::Money(a.current),
                Cell::Money(a.d1_30),
                Cell::Money(a.d31_60),
                Cell::Money(a.d61_90),
                Cell::Money(a.d90_plus),
                Cell::Money(a.total),
            ]
        })
        .collect();
    table(
        &mut wb,
        "Receivables aging",
        &[("As of".into(), aging.as_of.clone())],
        &[
            "Client",
            "Currency",
            "Not yet due",
            "1-30 days",
            "31-60 days",
            "61-90 days",
            "Over 90 days",
            "Total",
        ]
        .map(String::from),
        &rows,
    )?;
    let mut rows: Vec<Vec<Cell>> = stax
        .rows
        .iter()
        .map(|r| {
            vec![
                t(&r.name),
                t(r.currency.code()),
                t(r.rate.to_string()),
                Cell::Money(r.taxable),
                Cell::Money(r.tax),
                Cell::Int(r.invoices),
            ]
        })
        .collect();
    for p in &stax.payable {
        rows.push(vec![
            t("Currently owed to the tax authority"),
            t(p.currency().code()),
            Cell::Empty,
            Cell::Empty,
            Cell::Money(*p),
            Cell::Empty,
        ]);
    }
    table(
        &mut wb,
        "Sales tax",
        &[],
        &[
            "Tax".into(),
            "Currency".into(),
            "Rate %".into(),
            "Taxable sales".into(),
            "Tax charged".into(),
            "Invoices".into(),
        ],
        &rows,
    )?;

    // Clients list for reference
    let rows: Vec<Vec<Cell>> = list_clients(conn, true)?
        .iter()
        .map(|c| {
            vec![
                t(&c.name),
                t(&c.email),
                t(&c.tax_id),
                t(c.address.replace('\n', ", ")),
            ]
        })
        .collect();
    table(
        &mut wb,
        "Clients",
        &[],
        &["Name", "Email", "Tax ID", "Address"].map(String::from),
        &rows,
    )?;

    wb.save_to_buffer()
        .map_err(|e| LedgerError::Validation(format!("could not build the workbook: {e}")))
}
