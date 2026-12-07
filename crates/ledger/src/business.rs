//! Business profile, clients and tax rates: the reference data invoices are built from.
//!
//! One vault is one set of books. A separate business should be its own vault (its own
//! encryption key and backups); inside a vault, entries are classified personal or business.

use crate::error::{invalid, LedgerError, Result};
use database::now_rfc3339;
use finance_core::{Currency, Decimal};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

fn short(s: &str, max: usize, what: &str) -> Result<String> {
    let t = s.trim();
    if t.chars().count() > max {
        return invalid(format!("{what} must be at most {max} characters"));
    }
    Ok(t.to_string())
}

fn email_ok(s: &str) -> Result<()> {
    if !s.is_empty()
        && (!s.contains('@') || s.contains(char::is_whitespace) || s.chars().count() > 200)
    {
        return invalid("enter a valid email address or leave it empty");
    }
    Ok(())
}

// ------------------------------------------------------------------ profile

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusinessProfile {
    pub legal_name: String,
    pub address: String,
    pub tax_id: String,
    pub email: String,
    pub phone: String,
    pub invoice_prefix: String,
    pub invoice_next_number: i64,
    pub default_terms_days: i64,
    pub payment_instructions: String,
    pub footer_note: String,
}

pub fn get_profile(conn: &Connection) -> Result<BusinessProfile> {
    Ok(conn.query_row(
        "SELECT legal_name, address, tax_id, email, phone, invoice_prefix, invoice_next_number, default_terms_days,
                payment_instructions, footer_note FROM business_profile WHERE id = 1",
        [],
        |r| {
            Ok(BusinessProfile {
                legal_name: r.get(0)?,
                address: r.get(1)?,
                tax_id: r.get(2)?,
                email: r.get(3)?,
                phone: r.get(4)?,
                invoice_prefix: r.get(5)?,
                invoice_next_number: r.get(6)?,
                default_terms_days: r.get(7)?,
                payment_instructions: r.get(8)?,
                footer_note: r.get(9)?,
            })
        },
    )?)
}

pub fn set_profile(conn: &Connection, p: &BusinessProfile) -> Result<()> {
    let prefix = short(&p.invoice_prefix, 12, "invoice prefix")?;
    if prefix
        .chars()
        .any(|c| c.is_whitespace() || c == '/' || c == '\\')
    {
        return invalid("the invoice prefix cannot contain spaces or slashes");
    }
    if !(0..=365).contains(&p.default_terms_days) {
        return invalid("payment terms must be 0-365 days");
    }
    if p.invoice_next_number < 1 {
        return invalid("the next invoice number must be at least 1");
    }
    // The next number must not collide with one already issued (numbers are never reused).
    let clash: i64 = conn.query_row(
        "SELECT count(*) FROM invoices WHERE number = ?1",
        [format!("{prefix}{:04}", p.invoice_next_number)],
        |r| r.get(0),
    )?;
    if clash > 0 {
        return invalid("that invoice number is already used; choose a higher next number");
    }
    let email = short(&p.email, 200, "email")?;
    email_ok(&email)?;
    conn.execute(
        "UPDATE business_profile SET legal_name=?1, address=?2, tax_id=?3, email=?4, phone=?5, invoice_prefix=?6,
            invoice_next_number=?7, default_terms_days=?8, payment_instructions=?9, footer_note=?10, updated_at=?11 WHERE id = 1",
        params![
            short(&p.legal_name, 120, "business name")?,
            short(&p.address, 400, "address")?,
            short(&p.tax_id, 60, "tax ID")?,
            email,
            short(&p.phone, 40, "phone")?,
            prefix,
            p.invoice_next_number,
            p.default_terms_days,
            short(&p.payment_instructions, 1000, "payment instructions")?,
            short(&p.footer_note, 500, "footer")?,
            now_rfc3339()
        ],
    )?;
    Ok(())
}

// ------------------------------------------------------------------ clients

#[derive(Debug, Clone, Serialize)]
pub struct Client {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub tax_id: String,
    pub currency: Option<Currency>,
    pub terms_days: Option<i64>,
    pub notes: String,
    pub archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClientInput {
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub tax_id: String,
    pub currency: Option<Currency>,
    pub terms_days: Option<i64>,
    #[serde(default)]
    pub notes: String,
}

fn check_client(c: &ClientInput) -> Result<ClientInput> {
    let name = short(&c.name, 120, "client name")?;
    if name.is_empty() {
        return invalid("a client needs a name");
    }
    if c.terms_days.is_some_and(|d| !(0..=365).contains(&d)) {
        return invalid("payment terms must be 0-365 days");
    }
    let email = short(&c.email, 200, "email")?;
    email_ok(&email)?;
    Ok(ClientInput {
        name,
        email,
        phone: short(&c.phone, 40, "phone")?,
        address: short(&c.address, 400, "address")?,
        tax_id: short(&c.tax_id, 60, "tax ID")?,
        currency: c.currency,
        terms_days: c.terms_days,
        notes: short(&c.notes, 1000, "notes")?,
    })
}

fn row_to_client(r: &rusqlite::Row) -> rusqlite::Result<Client> {
    let cur: Option<String> = r.get(6)?;
    Ok(Client {
        id: r.get(0)?,
        name: r.get(1)?,
        email: r.get(2)?,
        phone: r.get(3)?,
        address: r.get(4)?,
        tax_id: r.get(5)?,
        currency: cur.and_then(|c| Currency::new(&c).ok()),
        terms_days: r.get(7)?,
        notes: r.get(8)?,
        archived: r.get::<_, i64>(9)? != 0,
    })
}

const CLIENT_COLS: &str =
    "id, name, email, phone, address, tax_id, currency, terms_days, notes, archived";

fn unique_name<T>(r: rusqlite::Result<T>, name: &str) -> Result<T> {
    r.map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            LedgerError::Validation(format!("a client named \"{name}\" already exists"))
        }
        other => other.into(),
    })
}

pub fn create_client(conn: &Connection, c: &ClientInput) -> Result<i64> {
    let c = check_client(c)?;
    unique_name(
        conn.execute(
            "INSERT INTO clients (name, email, phone, address, tax_id, currency, terms_days, notes, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![c.name, c.email, c.phone, c.address, c.tax_id, c.currency.map(|x| x.code().to_string()), c.terms_days, c.notes, now_rfc3339()],
        ),
        &c.name,
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update_client(conn: &Connection, id: i64, c: &ClientInput) -> Result<()> {
    let c = check_client(c)?;
    let n = unique_name(
        conn.execute(
            "UPDATE clients SET name=?2, email=?3, phone=?4, address=?5, tax_id=?6, currency=?7, terms_days=?8, notes=?9 WHERE id=?1",
            params![id, c.name, c.email, c.phone, c.address, c.tax_id, c.currency.map(|x| x.code().to_string()), c.terms_days, c.notes],
        ),
        &c.name,
    )?;
    if n == 0 {
        return Err(LedgerError::NotFound(format!("client #{id}")));
    }
    Ok(())
}

/// Clients are never deleted (invoices refer to them); archiving hides them from pickers.
pub fn set_client_archived(conn: &Connection, id: i64, archived: bool) -> Result<()> {
    if conn.execute(
        "UPDATE clients SET archived = ?2 WHERE id = ?1",
        params![id, i64::from(archived)],
    )? == 0
    {
        return Err(LedgerError::NotFound(format!("client #{id}")));
    }
    Ok(())
}

pub fn list_clients(conn: &Connection, include_archived: bool) -> Result<Vec<Client>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CLIENT_COLS} FROM clients WHERE (?1 = 1 OR archived = 0) ORDER BY name COLLATE NOCASE"
    ))?;
    let rows = stmt
        .query_map([i64::from(include_archived)], row_to_client)?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

pub fn get_client(conn: &Connection, id: i64) -> Result<Client> {
    conn.query_row(
        &format!("SELECT {CLIENT_COLS} FROM clients WHERE id = ?1"),
        [id],
        row_to_client,
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("client #{id}")))
}

// ------------------------------------------------------------------ tax rates

#[derive(Debug, Clone, Serialize)]
pub struct TaxRate {
    pub id: i64,
    pub name: String,
    /// Percent, e.g. `7` or `8.25`.
    pub rate: Decimal,
    pub archived: bool,
}

pub fn parse_rate(s: &str) -> Result<Decimal> {
    let t = s.trim();
    let plain = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
        && !t.starts_with('.')
        && !t.ends_with('.');
    let d = Decimal::from_str(t).ok().filter(|_| plain);
    match d {
        Some(d) if d <= Decimal::from(100) && d.normalize().scale() <= 4 => Ok(d.normalize()),
        _ => invalid(
            "a tax rate is a percentage from 0 to 100 with at most 4 decimals, like 7 or 8.25",
        ),
    }
}

pub fn create_tax_rate(conn: &Connection, name: &str, rate: &str) -> Result<i64> {
    let n = short(name, 60, "name")?;
    if n.is_empty() {
        return invalid("a tax rate needs a name");
    }
    let r = parse_rate(rate)?;
    conn.execute(
        "INSERT INTO tax_rates (name, rate) VALUES (?1, ?2)",
        params![n, r.to_string()],
    )
    .map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            LedgerError::Validation(format!("a tax rate named \"{n}\" already exists"))
        }
        other => other.into(),
    })?;
    Ok(conn.last_insert_rowid())
}

/// Existing invoices keep the rate they were issued with, so a rate can be archived freely.
pub fn set_tax_rate_archived(conn: &Connection, id: i64, archived: bool) -> Result<()> {
    if conn.execute(
        "UPDATE tax_rates SET archived = ?2 WHERE id = ?1",
        params![id, i64::from(archived)],
    )? == 0
    {
        return Err(LedgerError::NotFound(format!("tax rate #{id}")));
    }
    Ok(())
}

pub fn list_tax_rates(conn: &Connection, include_archived: bool) -> Result<Vec<TaxRate>> {
    let mut stmt = conn.prepare("SELECT id, name, rate, archived FROM tax_rates WHERE (?1 = 1 OR archived = 0) ORDER BY name COLLATE NOCASE")?;
    let raw: Vec<(i64, String, String, i64)> = stmt
        .query_map([i64::from(include_archived)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, name, rate, a)| {
            Ok(TaxRate {
                id,
                name,
                rate: Decimal::from_str(&rate)
                    .map_err(|_| LedgerError::Validation("stored rate is corrupt".into()))?,
                archived: a != 0,
            })
        })
        .collect()
}
