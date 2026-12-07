//! Invoices: draft -> issue -> payments -> (void).
//!
//! * A **draft** is only a document; it never touches the ledger and can be edited or deleted.
//! * **Issuing** assigns the next invoice number and posts one balanced entry (classified
//!   business): Dr accounts receivable for the total, Cr each income category for its net
//!   lines, Cr sales tax payable for the tax. Income is therefore recognised when the invoice is
//!   issued. An issued invoice is immutable; correct it by voiding and reissuing (numbers are
//!   never reused).
//! * A **payment** posts Dr the receiving account (and a fee expense if any) / Cr receivable,
//!   so receiving money never counts as income a second time. Record customer payments here,
//!   not as a separate income transaction.
//! * **Voiding** reverses the entry (history is kept). An invoice with payments must have
//!   them voided first.
//!
//! Exactness: line net = round_half_even(quantity x unit price); tax is computed per tax rate on
//! the sum of its taxable lines (round_half_even), so totals never drift from what the
//! ledger holds. One currency per invoice; payments must be in the invoice currency.

use crate::accounts::{get_account, system_account};
use crate::business::{get_client, get_profile, parse_rate};
use crate::dateutil::{add_days, fmt};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::{post_entry_tx, void_entry_tx};
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Decimal, Money};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;

const MAX_LINES: usize = 100;

fn overflow() -> LedgerError {
    LedgerError::Validation("amount out of range".into())
}
fn round_minor(d: Decimal) -> Result<i64> {
    i64::try_from(d.round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven))
        .map_err(|_| overflow())
}

// ------------------------------------------------------------------ system accounts

fn ensure_system(
    conn: &Connection,
    kind: &str,
    subtype: &str,
    name: &str,
    cur: Currency,
) -> Result<AccountId> {
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM accounts WHERE is_system = 1 AND subtype = ?1 AND currency = ?2",
            params![subtype, cur.code()],
            |r| r.get(0),
        )
        .optional()?
    {
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO accounts (uuid, kind, subtype, name, currency, is_system, include_in_budget, created_at) VALUES (?1,?2,?3,?4,?5,1,0,?6)",
        params![new_uuid(), kind, subtype, format!("{name} ({})", cur.code()), cur.code(), now_rfc3339()],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Accounts receivable for a currency, created on first use.
pub fn receivable_account(conn: &Connection, cur: Currency) -> Result<AccountId> {
    ensure_system(conn, "asset", "receivable", "Accounts receivable", cur)
}
/// Sales tax payable for a currency, created on first use.
pub fn sales_tax_account(conn: &Connection, cur: Currency) -> Result<AccountId> {
    ensure_system(conn, "liability", "sales_tax", "Sales tax payable", cur)
}

// ------------------------------------------------------------------ totals

#[derive(Debug, Clone, Deserialize)]
pub struct LineInput {
    pub description: String,
    /// Plain decimal, up to 4 places.
    pub quantity: String,
    /// Price per unit; may be negative for a discount line.
    pub unit_price: Money,
    /// Tax percent for this line, e.g. `7`; `None` = untaxed.
    pub tax_rate: Option<String>,
    pub tax_name: Option<String>,
    /// Income category; `None` = Uncategorized income.
    pub category_id: Option<AccountId>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaxLine {
    pub name: String,
    pub rate: Decimal,
    pub taxable: Money,
    pub tax: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Totals {
    pub nets: Vec<Money>,
    pub subtotal: Money,
    pub tax_lines: Vec<TaxLine>,
    pub tax: Money,
    pub total: Money,
}

fn parse_quantity(s: &str) -> Result<Decimal> {
    let t = s.trim();
    let plain = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
        && !t.starts_with('.')
        && !t.ends_with('.');
    match Decimal::from_str(t).ok().filter(|_| plain) {
        Some(d)
            if d > Decimal::ZERO
                && d <= Decimal::from(1_000_000_000)
                && d.normalize().scale() <= 4 =>
        {
            Ok(d.normalize())
        }
        _ => invalid("quantity must be a positive number with at most 4 decimals, like 1 or 2.5"),
    }
}

pub fn compute_totals(cur: Currency, lines: &[LineInput]) -> Result<Totals> {
    if lines.is_empty() {
        return invalid("add at least one line");
    }
    if lines.len() > MAX_LINES {
        return invalid(format!("at most {MAX_LINES} lines per invoice"));
    }
    let mut nets = vec![];
    let mut groups: BTreeMap<Decimal, (String, i64)> = BTreeMap::new();
    let mut subtotal = 0i64;
    for (i, l) in lines.iter().enumerate() {
        let n = i + 1;
        let d = l.description.trim();
        if d.is_empty() || d.chars().count() > 500 {
            return invalid(format!(
                "line {n}: a description of 1-500 characters is required"
            ));
        }
        if l.unit_price.currency() != cur {
            return invalid(format!("line {n}: the price must be in {cur}"));
        }
        if l.unit_price.minor().unsigned_abs() > 10_000_000_000_000 {
            return invalid(format!("line {n}: the price is too large"));
        }
        let qty = parse_quantity(&l.quantity)
            .map_err(|e| LedgerError::Validation(format!("line {n}: {e}")))?;
        let net = round_minor(
            Decimal::from(l.unit_price.minor())
                .checked_mul(qty)
                .ok_or_else(overflow)?,
        )?;
        subtotal = subtotal.checked_add(net).ok_or_else(overflow)?;
        nets.push(Money::new(cur, net));
        if let Some(rate) = &l.tax_rate {
            let r =
                parse_rate(rate).map_err(|e| LedgerError::Validation(format!("line {n}: {e}")))?;
            if r > Decimal::ZERO {
                let name = l
                    .tax_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map_or_else(|| format!("Tax {r}%"), str::to_string);
                let g = groups.entry(r).or_insert((name, 0));
                g.1 = g.1.checked_add(net).ok_or_else(overflow)?;
            }
        }
    }
    let mut tax_lines = vec![];
    let mut tax_total = 0i64;
    for (rate, (name, taxable)) in groups {
        let tax = round_minor(
            Decimal::from(taxable)
                .checked_mul(rate)
                .and_then(|x| x.checked_div(Decimal::from(100)))
                .ok_or_else(overflow)?,
        )?;
        tax_total = tax_total.checked_add(tax).ok_or_else(overflow)?;
        tax_lines.push(TaxLine {
            name,
            rate,
            taxable: Money::new(cur, taxable),
            tax: Money::new(cur, tax),
        });
    }
    let total = subtotal.checked_add(tax_total).ok_or_else(overflow)?;
    if total <= 0 {
        return invalid("the invoice total must be greater than zero");
    }
    Ok(Totals {
        nets,
        subtotal: Money::new(cur, subtotal),
        tax_lines,
        tax: Money::new(cur, tax_total),
        total: Money::new(cur, total),
    })
}

// ------------------------------------------------------------------ drafts

#[derive(Debug, Clone, Deserialize)]
pub struct DraftInput {
    pub client_id: i64,
    pub currency: Currency,
    pub issue_date: String,
    /// Defaults to the issue date plus the client's (or the business's default) terms.
    pub due_date: Option<String>,
    #[serde(default)]
    pub notes: String,
    pub lines: Vec<LineInput>,
}

fn check_draft(conn: &Connection, d: &DraftInput) -> Result<(String, String, Totals)> {
    let client = get_client(conn, d.client_id)?;
    if client.archived {
        return invalid("this client is archived");
    }
    let issue = check_date(&d.issue_date)?;
    let terms = match client.terms_days {
        Some(t) => t,
        None => get_profile(conn)?.default_terms_days,
    };
    let due = match &d.due_date {
        Some(x) => check_date(x)?,
        None => fmt(add_days(parse_date(&issue)?, terms)?),
    };
    if due < issue {
        return invalid("the due date cannot be before the issue date");
    }
    if d.notes.chars().count() > 2000 {
        return invalid("notes must be at most 2000 characters");
    }
    for l in &d.lines {
        if let Some(c) = l.category_id {
            if get_account(conn, c)?.kind != AccountKind::Income {
                return invalid("invoice lines can only use income categories");
            }
        }
    }
    let totals = compute_totals(d.currency, &d.lines)?;
    Ok((issue, due, totals))
}

fn write_lines(conn: &Connection, id: i64, d: &DraftInput, t: &Totals) -> Result<()> {
    for (i, l) in d.lines.iter().enumerate() {
        let rate = l
            .tax_rate
            .as_deref()
            .map(parse_rate)
            .transpose()?
            .filter(|r| *r > Decimal::ZERO);
        let name = t
            .tax_lines
            .iter()
            .find(|x| Some(x.rate) == rate)
            .map(|x| x.name.clone())
            .unwrap_or_default();
        conn.execute(
            "INSERT INTO invoice_lines (invoice_id, position, description, quantity, unit_price_minor, tax_rate, tax_name, category_id, net_minor)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                id,
                i64::try_from(i).unwrap_or(0),
                l.description.trim(),
                parse_quantity(&l.quantity)?.to_string(),
                l.unit_price.minor(),
                rate.map(|r| r.to_string()),
                name,
                l.category_id,
                t.nets.get(i).map_or(0, |m| m.minor())
            ],
        )?;
    }
    Ok(())
}

pub fn create_draft(conn: &mut Connection, d: &DraftInput) -> Result<i64> {
    let (issue, due, t) = check_draft(conn, d)?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO invoices (uuid, client_id, status, currency, issue_date, due_date, notes, subtotal_minor, tax_minor, total_minor, created_at)
         VALUES (?1,?2,'draft',?3,?4,?5,?6,?7,?8,?9,?10)",
        params![new_uuid(), d.client_id, d.currency.code(), issue, due, d.notes.trim(), t.subtotal.minor(), t.tax.minor(), t.total.minor(), now_rfc3339()],
    )?;
    let id = tx.last_insert_rowid();
    write_lines(&tx, id, d, &t)?;
    tx.commit()?;
    Ok(id)
}

fn status_of(conn: &Connection, id: i64) -> Result<String> {
    conn.query_row("SELECT status FROM invoices WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("invoice #{id}")))
}

pub fn update_draft(conn: &mut Connection, id: i64, d: &DraftInput) -> Result<()> {
    if status_of(conn, id)? != "draft" {
        return Err(LedgerError::Protected(
            "only a draft can be edited; void an issued invoice and create a new one".into(),
        ));
    }
    let (issue, due, t) = check_draft(conn, d)?;
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE invoices SET client_id=?2, currency=?3, issue_date=?4, due_date=?5, notes=?6, subtotal_minor=?7, tax_minor=?8, total_minor=?9 WHERE id=?1",
        params![id, d.client_id, d.currency.code(), issue, due, d.notes.trim(), t.subtotal.minor(), t.tax.minor(), t.total.minor()],
    )?;
    tx.execute("DELETE FROM invoice_lines WHERE invoice_id = ?1", [id])?;
    write_lines(&tx, id, d, &t)?;
    tx.commit()?;
    Ok(())
}

/// Drafts are documents, not ledger data, so they can be deleted outright.
pub fn delete_draft(conn: &mut Connection, id: i64) -> Result<()> {
    if status_of(conn, id)? != "draft" {
        return Err(LedgerError::Protected(
            "only drafts can be deleted; issued invoices are voided".into(),
        ));
    }
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM invoice_lines WHERE invoice_id = ?1", [id])?;
    tx.execute("DELETE FROM invoices WHERE id = ?1", [id])?;
    tx.commit()?;
    Ok(())
}

// ------------------------------------------------------------------ reading

#[derive(Debug, Clone, Serialize)]
pub struct InvoiceLineOut {
    pub position: i64,
    pub description: String,
    pub quantity: String,
    pub unit_price: Money,
    pub tax_rate: Option<String>,
    pub tax_name: String,
    pub category_id: Option<AccountId>,
    pub category_name: Option<String>,
    pub net: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentOut {
    pub id: i64,
    pub date: String,
    pub amount: Money,
    pub fee: Money,
    pub account_id: AccountId,
    pub account_name: String,
    pub entry_id: EntryId,
    pub note: String,
    pub voided: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct InvoiceDetail {
    pub id: i64,
    pub number: Option<String>,
    /// draft | unpaid | partial | paid | void
    pub status: String,
    pub overdue: bool,
    pub days_overdue: i64,
    pub client_id: i64,
    pub client_name: String,
    pub currency: Currency,
    pub issue_date: String,
    pub due_date: String,
    pub notes: String,
    pub lines: Vec<InvoiceLineOut>,
    pub tax_lines: Vec<TaxLine>,
    pub subtotal: Money,
    pub tax: Money,
    pub total: Money,
    pub paid: Money,
    pub balance: Money,
    pub payments: Vec<PaymentOut>,
    pub entry_id: Option<EntryId>,
    pub void_reason: String,
}

struct Head {
    id: i64,
    number: Option<String>,
    stored: String,
    client_id: i64,
    cur: Currency,
    issue: String,
    due: String,
    notes: String,
    subtotal: i64,
    tax: i64,
    total: i64,
    entry: Option<EntryId>,
    void_reason: String,
}

fn head(conn: &Connection, id: i64) -> Result<Head> {
    conn.query_row(
        "SELECT id, number, status, client_id, currency, issue_date, due_date, notes, subtotal_minor, tax_minor, total_minor, entry_id, void_reason
         FROM invoices WHERE id = ?1",
        [id],
        |r| {
            let cur: String = r.get(4)?;
            Ok(Head {
                id: r.get(0)?,
                number: r.get(1)?,
                stored: r.get(2)?,
                client_id: r.get(3)?,
                cur: Currency::new(&cur).map_err(|_| rusqlite::Error::InvalidQuery)?,
                issue: r.get(5)?,
                due: r.get(6)?,
                notes: r.get(7)?,
                subtotal: r.get(8)?,
                tax: r.get(9)?,
                total: r.get(10)?,
                entry: r.get(11)?,
                void_reason: r.get(12)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("invoice #{id}")))
}

fn paid_of(conn: &Connection, id: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COALESCE(SUM(amount_minor),0) FROM invoice_payments WHERE invoice_id = ?1 AND voided = 0", [id], |r| r.get(0))?)
}

fn derive(stored: &str, total: i64, paid: i64) -> &'static str {
    match stored {
        "draft" => "draft",
        "void" => "void",
        _ if paid >= total => "paid",
        _ if paid > 0 => "partial",
        _ => "unpaid",
    }
}

fn overdue_days(due: &str, today: &str, status: &str, balance: i64) -> Result<i64> {
    if balance <= 0 || !matches!(status, "unpaid" | "partial") {
        return Ok(0);
    }
    let d = (parse_date(today)? - parse_date(due)?).whole_days();
    Ok(d.max(0))
}

pub fn get(conn: &Connection, id: i64, today: &str) -> Result<InvoiceDetail> {
    let today = check_date(today)?;
    let h = head(conn, id)?;
    let client = get_client(conn, h.client_id)?;
    let mut stmt = conn.prepare(
        "SELECT l.position, l.description, l.quantity, l.unit_price_minor, l.tax_rate, l.tax_name, l.category_id, a.name, l.net_minor
         FROM invoice_lines l LEFT JOIN accounts a ON a.id = l.category_id WHERE l.invoice_id = ?1 ORDER BY l.position",
    )?;
    let lines: Vec<InvoiceLineOut> = stmt
        .query_map([id], |r| {
            Ok(InvoiceLineOut {
                position: r.get(0)?,
                description: r.get(1)?,
                quantity: r.get(2)?,
                unit_price: Money::new(h.cur, r.get(3)?),
                tax_rate: r.get(4)?,
                tax_name: r.get(5)?,
                category_id: r.get(6)?,
                category_name: r.get(7)?,
                net: Money::new(h.cur, r.get(8)?),
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let inputs: Vec<LineInput> = lines
        .iter()
        .map(|l| LineInput {
            description: l.description.clone(),
            quantity: l.quantity.clone(),
            unit_price: l.unit_price,
            tax_rate: l.tax_rate.clone(),
            tax_name: Some(l.tax_name.clone()),
            category_id: l.category_id,
        })
        .collect();
    let tax_lines = compute_totals(h.cur, &inputs)
        .map(|t| t.tax_lines)
        .unwrap_or_default();
    let mut stmt = conn.prepare(
        "SELECT p.id, p.pay_date, p.amount_minor, p.fee_minor, p.account_id, a.name, p.entry_id, p.note, p.voided
         FROM invoice_payments p JOIN accounts a ON a.id = p.account_id WHERE p.invoice_id = ?1 ORDER BY p.pay_date, p.id",
    )?;
    let payments: Vec<PaymentOut> = stmt
        .query_map([id], |r| {
            Ok(PaymentOut {
                id: r.get(0)?,
                date: r.get(1)?,
                amount: Money::new(h.cur, r.get(2)?),
                fee: Money::new(h.cur, r.get(3)?),
                account_id: r.get(4)?,
                account_name: r.get(5)?,
                entry_id: r.get(6)?,
                note: r.get(7)?,
                voided: r.get::<_, i64>(8)? != 0,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    let paid = paid_of(conn, id)?;
    let status = derive(&h.stored, h.total, paid);
    let balance = if matches!(status, "void" | "draft") {
        h.total
    } else {
        h.total - paid
    };
    let od = overdue_days(&h.due, &today, status, balance)?;
    Ok(InvoiceDetail {
        id: h.id,
        number: h.number,
        status: status.into(),
        overdue: od > 0,
        days_overdue: od,
        client_id: h.client_id,
        client_name: client.name,
        currency: h.cur,
        issue_date: h.issue,
        due_date: h.due,
        notes: h.notes,
        lines,
        tax_lines,
        subtotal: Money::new(h.cur, h.subtotal),
        tax: Money::new(h.cur, h.tax),
        total: Money::new(h.cur, h.total),
        paid: Money::new(h.cur, if status == "void" { 0 } else { paid }),
        balance: Money::new(h.cur, balance),
        payments,
        entry_id: h.entry,
        void_reason: h.void_reason,
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListFilter {
    /// draft | open | paid | overdue | void; empty = all
    pub status: Option<String>,
    pub client_id: Option<i64>,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InvoiceRow {
    pub id: i64,
    pub number: Option<String>,
    pub status: String,
    pub overdue: bool,
    pub days_overdue: i64,
    pub client_id: i64,
    pub client_name: String,
    pub currency: Currency,
    pub issue_date: String,
    pub due_date: String,
    pub total: Money,
    pub paid: Money,
    pub balance: Money,
}

#[allow(clippy::type_complexity)]
/// All matching invoices, newest first. Deliberately unlimited: the aging, overview and sales-tax
/// reports are built on this, and a silent cap would drop the oldest (often overdue) invoices.
pub fn list(conn: &Connection, f: &ListFilter, today: &str) -> Result<Vec<InvoiceRow>> {
    let today = check_date(today)?;
    let from = f.from.as_deref().map(check_date).transpose()?;
    let to = f.to.as_deref().map(check_date).transpose()?;
    let mut stmt = conn.prepare(
        "SELECT i.id, i.number, i.status, i.client_id, c.name, i.currency, i.issue_date, i.due_date, i.total_minor,
                COALESCE((SELECT SUM(amount_minor) FROM invoice_payments p WHERE p.invoice_id = i.id AND p.voided = 0), 0)
         FROM invoices i JOIN clients c ON c.id = i.client_id
         WHERE (?1 IS NULL OR i.client_id = ?1) AND (?2 IS NULL OR i.issue_date >= ?2) AND (?3 IS NULL OR i.issue_date <= ?3)
         ORDER BY i.issue_date DESC, i.id DESC",
    )?;
    let raw: Vec<(
        i64,
        Option<String>,
        String,
        i64,
        String,
        String,
        String,
        String,
        i64,
        i64,
    )> = stmt
        .query_map(params![f.client_id, from, to], |r| {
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
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = vec![];
    for (id, number, stored, client_id, client_name, cur, issue, due, total, paid) in raw {
        let cur = Currency::new(&cur)?;
        let status = derive(&stored, total, paid);
        let balance = if matches!(status, "void" | "draft") {
            total
        } else {
            total - paid
        };
        let od = overdue_days(&due, &today, status, balance)?;
        let keep = match f.status.as_deref().filter(|s| !s.is_empty()) {
            None => true,
            Some("draft") => status == "draft",
            Some("open") => matches!(status, "unpaid" | "partial"),
            Some("paid") => status == "paid",
            Some("overdue") => od > 0,
            Some("void") => status == "void",
            Some(other) => return invalid(format!("unknown status filter {other:?}")),
        };
        if keep {
            out.push(InvoiceRow {
                id,
                number,
                status: status.into(),
                overdue: od > 0,
                days_overdue: od,
                client_id,
                client_name,
                currency: cur,
                issue_date: issue,
                due_date: due,
                total: Money::new(cur, total),
                paid: Money::new(cur, if status == "void" { 0 } else { paid }),
                balance: Money::new(cur, balance),
            });
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ issue / pay / void

fn stored_inputs(conn: &Connection, id: i64, cur: Currency) -> Result<Vec<LineInput>> {
    let mut stmt = conn.prepare(
        "SELECT description, quantity, unit_price_minor, tax_rate, tax_name, category_id FROM invoice_lines WHERE invoice_id = ?1 ORDER BY position",
    )?;
    let rows = stmt
        .query_map([id], |r| {
            Ok(LineInput {
                description: r.get(0)?,
                quantity: r.get(1)?,
                unit_price: Money::new(cur, r.get(2)?),
                tax_rate: r.get(3)?,
                tax_name: r.get(4)?,
                category_id: r.get(5)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// Issue a draft: assign its number and post it to the ledger.
pub fn issue(conn: &mut Connection, id: i64, today: &str) -> Result<InvoiceDetail> {
    let h = head(conn, id)?;
    if h.stored != "draft" {
        return Err(LedgerError::Protected(
            "this invoice has already been issued".into(),
        ));
    }
    let client = get_client(conn, h.client_id)?;
    let inputs = stored_inputs(conn, id, h.cur)?;
    let t = compute_totals(h.cur, &inputs)?;
    if t.total.minor() != h.total {
        return invalid("the saved totals do not match the lines; reopen and save the draft again");
    }
    for l in &inputs {
        if let Some(c) = l.category_id {
            if get_account(conn, c)?.kind != AccountKind::Income {
                return invalid("a line's category is no longer an income category");
            }
        }
    }
    let ar = receivable_account(conn, h.cur)?;
    let tax_acct = if t.tax.minor() != 0 {
        Some(sales_tax_account(conn, h.cur)?)
    } else {
        None
    };
    let fallback = system_account(conn, "uncategorized_income")?;
    let profile = get_profile(conn)?;
    let number = format!(
        "{}{:04}",
        profile.invoice_prefix, profile.invoice_next_number
    );
    let taken: i64 = conn.query_row(
        "SELECT count(*) FROM invoices WHERE number = ?1",
        [&number],
        |r| r.get(0),
    )?;
    if taken > 0 {
        return invalid(format!("invoice number {number} is already used; set a higher next number in the business profile"));
    }
    let mut by_cat: BTreeMap<AccountId, i64> = BTreeMap::new();
    for (l, net) in inputs.iter().zip(&t.nets) {
        *by_cat.entry(l.category_id.unwrap_or(fallback)).or_default() += net.minor();
    }
    let cur = h.cur;
    let mut postings = vec![NewPosting {
        account_id: ar,
        amount: t.total,
        memo: String::new(),
        status: Status::Pending,
    }];
    for (cat, net) in by_cat {
        if net != 0 {
            postings.push(NewPosting {
                account_id: cat,
                amount: Money::new(cur, -net),
                memo: String::new(),
                status: Status::Pending,
            });
        }
    }
    if let Some(ta) = tax_acct {
        postings.push(NewPosting {
            account_id: ta,
            amount: t.tax.checked_neg()?,
            memo: String::new(),
            status: Status::Pending,
        });
    }
    let tx = conn.transaction()?;
    let entry_id = post_entry_tx(
        &tx,
        &NewEntry {
            date: h.issue.clone(),
            posted_date: None,
            kind: EntryKind::Income,
            payee: Some(client.name.clone()),
            memo: format!("Invoice {number}"),
            reference: number.clone(),
            exchange_rate: None,
            classification: Classification::Business,
            tags: vec![],
            postings,
        },
    )?;
    let now = now_rfc3339();
    tx.execute(
        "UPDATE invoices SET status='issued', number=?2, entry_id=?3, issued_at=?4 WHERE id=?1",
        params![id, number, entry_id, now],
    )?;
    tx.execute(
        "UPDATE business_profile SET invoice_next_number = invoice_next_number + 1 WHERE id = 1",
        [],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1,'invoice_issued',?2)",
        params![now, format!("invoice {number}")],
    )?;
    tx.commit()?;
    get(conn, id, today)
}

#[derive(Debug, Clone, Deserialize)]
pub struct PaymentInput {
    pub invoice_id: i64,
    pub date: String,
    /// Amount applied to the invoice (what the client paid, before any fee).
    pub amount: Money,
    /// Receiving account.
    pub account_id: AccountId,
    /// Processor or bank fee taken out of the payment, recorded as an expense.
    pub fee: Option<Money>,
    #[serde(default)]
    pub note: String,
}

pub fn record_payment(
    conn: &mut Connection,
    p: &PaymentInput,
    today: &str,
) -> Result<InvoiceDetail> {
    let h = head(conn, p.invoice_id)?;
    if h.stored != "issued" {
        return invalid("payments can only be recorded against an issued invoice");
    }
    let date = check_date(&p.date)?;
    if date < h.issue {
        return invalid("a payment cannot be dated before the invoice");
    }
    if p.amount.currency() != h.cur {
        return invalid(format!(
            "this invoice is in {}; record the payment in {}",
            h.cur, h.cur
        ));
    }
    let fee = p.fee.unwrap_or(Money::zero(h.cur));
    if fee.currency() != h.cur || fee.minor() < 0 || fee.minor() >= p.amount.minor().max(1) {
        return invalid(
            "the fee must be in the invoice currency, not negative, and less than the payment",
        );
    }
    let balance = h.total - paid_of(conn, h.id)?;
    if p.amount.minor() <= 0 {
        return invalid("the payment must be greater than zero");
    }
    if p.amount.minor() > balance {
        return invalid(
            "that is more than the invoice balance; record at most the amount still owed",
        );
    }
    if p.note.chars().count() > 300 {
        return invalid("note must be at most 300 characters");
    }
    let acct = get_account(conn, p.account_id)?;
    if acct.kind != AccountKind::Asset
        || acct.is_system
        || acct.is_archived
        || acct.currency != Some(h.cur)
    {
        return invalid(format!(
            "choose an open asset account in {} to receive the payment",
            h.cur
        ));
    }
    // An investment holding is carried at its lots; money paid straight into it would desync them.
    let is_holding: i64 = conn.query_row(
        "SELECT count(*) FROM holdings WHERE holding_account_id = ?1",
        [p.account_id],
        |r| r.get(0),
    )?;
    if is_holding > 0 {
        return invalid("that account is an investment holding; choose your bank or cash account");
    }
    let client = get_client(conn, h.client_id)?;
    let ar = receivable_account(conn, h.cur)?;
    let received = p.amount.checked_sub(fee)?;
    let mut postings = vec![NewPosting {
        account_id: p.account_id,
        amount: received,
        memo: String::new(),
        status: Status::Pending,
    }];
    if fee.minor() > 0 {
        postings.push(NewPosting {
            account_id: system_account(conn, "interest_fees")?,
            amount: fee,
            memo: "payment fee".into(),
            status: Status::Pending,
        });
    }
    postings.push(NewPosting {
        account_id: ar,
        amount: p.amount.checked_neg()?,
        memo: String::new(),
        status: Status::Pending,
    });
    let number = h.number.clone().unwrap_or_default();
    let tx = conn.transaction()?;
    let entry_id = post_entry_tx(
        &tx,
        &NewEntry {
            date: date.clone(),
            posted_date: None,
            kind: EntryKind::Transfer,
            payee: Some(client.name),
            memo: format!("Payment for invoice {number}"),
            reference: number,
            exchange_rate: None,
            classification: Classification::Business,
            tags: vec![],
            postings,
        },
    )?;
    tx.execute(
        "INSERT INTO invoice_payments (invoice_id, pay_date, amount_minor, fee_minor, account_id, entry_id, note, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![h.id, date, p.amount.minor(), fee.minor(), p.account_id, entry_id, p.note.trim(), now_rfc3339()],
    )?;
    tx.commit()?;
    get(conn, p.invoice_id, today)
}

pub fn void_payment(
    conn: &mut Connection,
    payment_id: i64,
    reason: &str,
    today: &str,
) -> Result<InvoiceDetail> {
    if reason.trim().is_empty() {
        return invalid("give a reason; it is recorded in the audit log");
    }
    let (invoice_id, entry_id, voided): (i64, EntryId, i64) = conn
        .query_row(
            "SELECT invoice_id, entry_id, voided FROM invoice_payments WHERE id = ?1",
            [payment_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("payment #{payment_id}")))?;
    if voided != 0 {
        return invalid("this payment was already voided");
    }
    let tx = conn.transaction()?;
    void_entry_tx(
        &tx,
        entry_id,
        &format!("invoice payment voided: {}", reason.trim()),
    )?;
    tx.execute(
        "UPDATE invoice_payments SET voided = 1 WHERE id = ?1",
        [payment_id],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1,'invoice_payment_voided',?2)",
        params![
            now_rfc3339(),
            format!("payment #{payment_id}. Reason: {}", reason.trim())
        ],
    )?;
    tx.commit()?;
    get(conn, invoice_id, today)
}

pub fn void_invoice(
    conn: &mut Connection,
    id: i64,
    reason: &str,
    today: &str,
) -> Result<InvoiceDetail> {
    if reason.trim().is_empty() {
        return invalid("give a reason; it is recorded in the audit log");
    }
    let h = head(conn, id)?;
    if h.stored != "issued" {
        return invalid("only an issued invoice can be voided (delete a draft instead)");
    }
    if paid_of(conn, id)? > 0 {
        return invalid("this invoice has payments; void them first");
    }
    let entry = h
        .entry
        .ok_or_else(|| LedgerError::Validation("invoice has no ledger entry".into()))?;
    let tx = conn.transaction()?;
    void_entry_tx(
        &tx,
        entry,
        &format!(
            "invoice {} voided: {}",
            h.number.clone().unwrap_or_default(),
            reason.trim()
        ),
    )?;
    let now = now_rfc3339();
    tx.execute(
        "UPDATE invoices SET status='void', voided_at=?2, void_reason=?3 WHERE id=?1",
        params![id, now, reason.trim()],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1,'invoice_voided',?2)",
        params![
            now,
            format!(
                "invoice {}. Reason: {}",
                h.number.unwrap_or_default(),
                reason.trim()
            )
        ],
    )?;
    tx.commit()?;
    get(conn, id, today)
}

// ------------------------------------------------------------------ printable invoice

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn money_text(m: Money) -> String {
    let d = m.to_decimal();
    let neg = d.is_sign_negative() && !d.is_zero();
    let s = d.abs().to_string();
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let frac = if frac.is_empty() {
        String::new()
    } else {
        format!(".{frac}")
    };
    format!(
        "{}{}{} {}",
        if neg { "-" } else { "" },
        grouped,
        frac,
        m.currency().code()
    )
}

/// Self-contained printable invoice (no scripts, no external resources; all text escaped).
pub fn html(conn: &Connection, id: i64, today: &str) -> Result<String> {
    let d = get(conn, id, today)?;
    let b = get_profile(conn)?;
    let c = get_client(conn, d.client_id)?;
    let multiline = |s: &str| esc(s).replace('\n', "<br>");
    let title = d.number.clone().unwrap_or_else(|| "DRAFT".into());
    let mut o = String::new();
    o.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    o.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">");
    o.push_str(&format!("<title>Invoice {}</title>", esc(&title)));
    o.push_str("<style>body{font:14px/1.4 system-ui,sans-serif;color:#111;max-width:760px;margin:2rem auto;padding:0 1rem}h1{margin:0}table{width:100%;border-collapse:collapse;margin:1rem 0}th,td{padding:.4rem;border-bottom:1px solid #ccc;text-align:left}td.n,th.n{text-align:right;font-variant-numeric:tabular-nums}.tot td{border:0}.big{font-size:1.1rem;font-weight:700}.muted{color:#555}.stamp{float:right;border:2px solid #555;padding:.2rem .6rem;font-weight:700;letter-spacing:.1em}@media print{body{margin:0}}</style></head><body>");
    o.push_str(&format!(
        "<div class=\"stamp\">{}</div>",
        esc(&d.status.to_uppercase())
    ));
    o.push_str(&format!(
        "<h1>{}</h1>",
        esc(if b.legal_name.is_empty() {
            "Invoice"
        } else {
            &b.legal_name
        })
    ));
    o.push_str(&format!(
        "<p class=\"muted\">{}{}{}</p>",
        multiline(&b.address),
        if b.tax_id.is_empty() {
            String::new()
        } else {
            format!("<br>Tax ID: {}", esc(&b.tax_id))
        },
        if b.email.is_empty() {
            String::new()
        } else {
            format!("<br>{}", esc(&b.email))
        }
    ));
    o.push_str(&format!("<h2>Invoice {}</h2>", esc(&title)));
    o.push_str(&format!(
        "<p>Issued: {}<br>Due: {}</p>",
        esc(&d.issue_date),
        esc(&d.due_date)
    ));
    o.push_str(&format!(
        "<p><b>Bill to</b><br>{}<br>{}{}</p>",
        esc(&c.name),
        multiline(&c.address),
        if c.tax_id.is_empty() {
            String::new()
        } else {
            format!("<br>Tax ID: {}", esc(&c.tax_id))
        }
    ));
    o.push_str("<table><thead><tr><th>Description</th><th class=\"n\">Qty</th><th class=\"n\">Unit price</th><th class=\"n\">Tax</th><th class=\"n\">Amount</th></tr></thead><tbody>");
    for l in &d.lines {
        o.push_str(&format!(
            "<tr><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>",
            esc(&l.description),
            esc(&l.quantity),
            esc(&money_text(l.unit_price)),
            l.tax_rate.as_deref().map_or(String::new(), |r| format!("{}%", esc(r))),
            esc(&money_text(l.net))
        ));
    }
    o.push_str("</tbody></table><table class=\"tot\"><tbody>");
    o.push_str(&format!(
        "<tr><td class=\"n\">Subtotal</td><td class=\"n\">{}</td></tr>",
        esc(&money_text(d.subtotal))
    ));
    for t in &d.tax_lines {
        o.push_str(&format!(
            "<tr><td class=\"n\">{} ({}%)</td><td class=\"n\">{}</td></tr>",
            esc(&t.name),
            t.rate,
            esc(&money_text(t.tax))
        ));
    }
    o.push_str(&format!(
        "<tr class=\"big\"><td class=\"n\">Total</td><td class=\"n\">{}</td></tr>",
        esc(&money_text(d.total))
    ));
    if d.paid.minor() != 0 {
        o.push_str(&format!(
            "<tr><td class=\"n\">Paid</td><td class=\"n\">{}</td></tr>",
            esc(&money_text(d.paid))
        ));
        o.push_str(&format!(
            "<tr class=\"big\"><td class=\"n\">Balance due</td><td class=\"n\">{}</td></tr>",
            esc(&money_text(d.balance))
        ));
    }
    o.push_str("</tbody></table>");
    if !b.payment_instructions.is_empty() {
        o.push_str(&format!(
            "<p><b>How to pay</b><br>{}</p>",
            multiline(&b.payment_instructions)
        ));
    }
    if !d.notes.is_empty() {
        o.push_str(&format!("<p>{}</p>", multiline(&d.notes)));
    }
    if !b.footer_note.is_empty() {
        o.push_str(&format!(
            "<p class=\"muted\">{}</p>",
            multiline(&b.footer_note)
        ));
    }
    o.push_str("</body></html>");
    Ok(o)
}
