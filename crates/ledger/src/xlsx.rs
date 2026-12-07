//! XLSX export of a report.
//!
//! Text is always written as a *string* cell (never a formula), so a payee such
//! as `=HYPERLINK(...)` is shown literally and cannot execute. Money is written
//! as a number only when its decimal text round-trips through a double without
//! losing digits (15 significant digits); otherwise it is written as text so no
//! amount is ever silently altered. No arithmetic is done on floats.

use crate::error::{LedgerError, Result};
use crate::reports::{decimal_of, Cell, Report};
use rust_xlsxwriter::{Format, Workbook, Worksheet};

pub(crate) fn xe(e: rust_xlsxwriter::XlsxError) -> LedgerError {
    LedgerError::Validation(format!("could not build the spreadsheet: {e}"))
}

pub(crate) fn exact_f64(text: &str) -> Option<f64> {
    let sig = text.chars().filter(char::is_ascii_digit).count();
    if sig > 15 {
        return None;
    }
    text.parse::<f64>().ok().filter(|f| f.is_finite())
}

pub(crate) fn money_format(exp: u32) -> Format {
    let fmt = match exp {
        0 => "#,##0".to_string(),
        n => format!("#,##0.{}", "0".repeat(usize::try_from(n).unwrap_or(2))),
    };
    Format::new().set_num_format(fmt)
}

pub(crate) fn put_text(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    s: &str,
    f: Option<&Format>,
) -> Result<()> {
    match f {
        Some(f) => ws.write_string_with_format(row, col, s, f),
        None => ws.write_string(row, col, s),
    }
    .map(|_| ())
    .map_err(xe)
}

pub fn to_xlsx(r: &Report) -> Result<Vec<u8>> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Report").map_err(xe)?;
    let bold = Format::new().set_bold();
    let m = &r.meta;
    let filters = serde_json::to_string(&m.filters).unwrap_or_default();
    let mut meta: Vec<(&str, String)> = vec![
        ("Report", m.title.clone()),
        ("Date range", format!("{} to {}", m.from, m.to)),
        ("Reporting currency", m.reporting_currency.clone()),
        ("Valuation date", m.valuation_date.clone()),
        ("Basis", m.basis.clone()),
        ("Filters", filters),
    ];
    if let Some(b) = &m.budget {
        meta.push(("Budget", b.clone()));
    }
    meta.push(("Generated", m.generated_at.clone()));
    for d in &m.missing_data {
        meta.push(("Known gap", d.clone()));
    }
    let mut row: u32 = 0;
    for (k, v) in &meta {
        put_text(ws, row, 0, k, Some(&bold))?;
        put_text(ws, row, 1, v, None)?;
        row += 1;
    }
    row += 1;
    if r.rows.len() >= 1_000_000 {
        return Err(LedgerError::Validation(
            "report has too many rows for a spreadsheet; narrow the date range".into(),
        ));
    }
    for (c, col) in r.columns.iter().enumerate() {
        put_text(
            ws,
            row,
            u16::try_from(c).unwrap_or(0),
            &col.label,
            Some(&bold),
        )?;
    }
    row += 1;
    let pct = Format::new().set_num_format("0.0\"%\"");
    for rr in &r.rows {
        for (c, cell) in rr.cells.iter().enumerate() {
            let col = u16::try_from(c).unwrap_or(0);
            match cell {
                Cell::Text(t) => put_text(ws, row, col, t, rr.emphasis.then_some(&bold))?,
                Cell::Money(mo) => {
                    let text = decimal_of(*mo);
                    match exact_f64(&text) {
                        Some(n) => {
                            ws.write_number_with_format(
                                row,
                                col,
                                n,
                                &money_format(mo.currency().exponent()),
                            )
                            .map_err(xe)?;
                        }
                        None => put_text(ws, row, col, &text, None)?,
                    }
                }
                Cell::Pct(p) => match exact_f64(p) {
                    Some(n) => {
                        ws.write_number_with_format(row, col, n, &pct).map_err(xe)?;
                    }
                    None => put_text(ws, row, col, p, None)?,
                },
                Cell::Int(i) => {
                    ws.write_string(row, col, i.to_string()).map_err(xe)?;
                }
                Cell::Empty => {}
            }
        }
        row += 1;
    }
    ws.set_column_width(0, 34).map_err(xe)?;
    for c in 1..r.columns.len().max(2) {
        ws.set_column_width(u16::try_from(c).unwrap_or(1), 18)
            .map_err(xe)?;
    }
    wb.save_to_buffer().map_err(xe)
}
