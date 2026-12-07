use crate::error::{invalid, LedgerError, Result};
use crate::journal::{normalize_payee, post_entry_tx};
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Decimal, Money};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

const ACCOUNT_COLS: &str =
    "id, uuid, kind, subtype, name, parent_id, currency, institution, masked_number,
    credit_limit_minor, interest_rate, notes, icon, color, group_name, is_system, is_archived,
    include_in_budget, include_in_networth";

fn row_to_account(r: &Row) -> rusqlite::Result<Account> {
    let to_err = |e: String| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, e.into())
    };
    let kind: String = r.get(2)?;
    let cur: Option<String> = r.get(6)?;
    let currency = cur
        .as_deref()
        .map(Currency::new)
        .transpose()
        .map_err(|e| to_err(e.to_string()))?;
    let limit: Option<i64> = r.get(9)?;
    let rate: Option<String> = r.get(10)?;
    Ok(Account {
        id: r.get(0)?,
        uuid: r.get(1)?,
        kind: AccountKind::parse(&kind).map_err(|e| to_err(e.to_string()))?,
        subtype: r.get(3)?,
        name: r.get(4)?,
        parent_id: r.get(5)?,
        currency,
        institution: r.get(7)?,
        masked_number: r.get(8)?,
        credit_limit: match (limit, currency) {
            (Some(m), Some(c)) => Some(Money::new(c, m)),
            _ => None,
        },
        interest_rate: rate
            .as_deref()
            .map(Decimal::from_str)
            .transpose()
            .map_err(|e| to_err(e.to_string()))?,
        notes: r.get(11)?,
        icon: r.get(12)?,
        color: r.get(13)?,
        group_name: r.get(14)?,
        is_system: r.get::<_, i64>(15)? != 0,
        is_archived: r.get::<_, i64>(16)? != 0,
        include_in_budget: r.get::<_, i64>(17)? != 0,
        include_in_networth: r.get::<_, i64>(18)? != 0,
    })
}

fn friendly(e: rusqlite::Error) -> LedgerError {
    if let rusqlite::Error::SqliteFailure(f, _) = &e {
        if f.code == rusqlite::ErrorCode::ConstraintViolation {
            return LedgerError::Validation(
                "an account or category with that name already exists here".into(),
            );
        }
    }
    e.into()
}

pub fn get_account(conn: &Connection, id: AccountId) -> Result<Account> {
    conn.query_row(
        &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE id = ?1"),
        [id],
        row_to_account,
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("account #{id}")))
}

pub fn list_accounts(
    conn: &Connection,
    kinds: &[AccountKind],
    include_archived: bool,
) -> Result<Vec<Account>> {
    let placeholders = kinds
        .iter()
        .map(|k| format!("'{}'", k.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT {ACCOUNT_COLS} FROM accounts WHERE kind IN ({placeholders}) {} ORDER BY sort_order, kind, lower(name)",
        if include_archived { "" } else { "AND is_archived = 0" }
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], row_to_account)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Well-known system accounts, found by subtype.
pub fn system_account(conn: &Connection, subtype: &str) -> Result<AccountId> {
    conn.query_row(
        "SELECT id FROM accounts WHERE is_system = 1 AND subtype = ?1",
        [subtype],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| LedgerError::NotFound(format!("system account {subtype:?}")))
}

fn insert_account(
    conn: &Connection,
    kind: AccountKind,
    subtype: &str,
    name: &str,
    parent: Option<AccountId>,
    system: bool,
) -> Result<AccountId> {
    conn.execute(
        "INSERT INTO accounts (uuid, kind, subtype, name, parent_id, is_system, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![new_uuid(), kind.as_str(), subtype, name, parent, i64::from(system), now_rfc3339()],
    )
    .map_err(friendly)?;
    Ok(conn.last_insert_rowid())
}

pub const STARTER_INCOME: &[&str] = &[
    "Salary",
    "Consulting",
    "Freelance income",
    "SaaS revenue",
    "Affiliate commissions",
    "Sponsorships",
    "Membership revenue",
    "Investment income",
    "Rental income",
    "Other income",
];
pub const STARTER_EXPENSE: &[&str] = &[
    "Housing",
    "Utilities",
    "Food and groceries",
    "Transportation",
    "Healthcare",
    "Insurance",
    "Entertainment",
    "Shopping",
    "Travel",
    "Education",
    "Software subscriptions",
    "Business expenses",
    "Taxes",
    "Other expenses",
];

/// Creates equity/system accounts and starter categories. Idempotent.
pub fn init_chart(conn: &Connection) -> Result<()> {
    let exists: i64 = conn.query_row(
        "SELECT count(*) FROM accounts WHERE is_system = 1",
        [],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Ok(());
    }
    insert_account(
        conn,
        AccountKind::Equity,
        "opening_equity",
        "Opening Balances",
        None,
        true,
    )?;
    insert_account(
        conn,
        AccountKind::Equity,
        "trading",
        "Currency Trading",
        None,
        true,
    )?;
    insert_account(
        conn,
        AccountKind::Equity,
        "adjustment",
        "Balance Adjustments",
        None,
        true,
    )?;
    insert_account(
        conn,
        AccountKind::Expense,
        "interest_fees",
        "Interest and fees",
        None,
        true,
    )?;
    insert_account(
        conn,
        AccountKind::Expense,
        "uncategorized",
        "Uncategorized",
        None,
        true,
    )?;
    insert_account(
        conn,
        AccountKind::Income,
        "uncategorized_income",
        "Uncategorized income",
        None,
        true,
    )?;
    for n in STARTER_INCOME {
        insert_account(conn, AccountKind::Income, "category", n, None, false)?;
    }
    for n in STARTER_EXPENSE {
        insert_account(conn, AccountKind::Expense, "category", n, None, false)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewAccount {
    pub name: String,
    pub kind: AccountKind,
    pub subtype: String,
    pub currency: Currency,
    #[serde(default)]
    pub institution: String,
    #[serde(default)]
    pub masked_number: String,
    pub credit_limit: Option<Money>,
    pub interest_rate: Option<Decimal>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub group_name: String,
    #[serde(default = "yes")]
    pub include_in_budget: bool,
    #[serde(default = "yes")]
    pub include_in_networth: bool,
    /// Balance as the user thinks of it: money held (asset) or money owed
    /// (liability, entered positive). Recorded as a ledger entry vs. Opening Balances.
    pub opening_balance: Option<Money>,
    pub opening_date: Option<String>,
}
fn yes() -> bool {
    true
}

pub fn create_account(conn: &mut Connection, a: &NewAccount) -> Result<AccountId> {
    let name = a.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("account name must be 1-120 characters");
    }
    if !a.kind.is_real() {
        return invalid(
            "accounts must be assets or liabilities (use categories for income/expense)",
        );
    }
    let allowed = if a.kind == AccountKind::Asset {
        ASSET_SUBTYPES
    } else {
        LIABILITY_SUBTYPES
    };
    if !allowed.contains(&a.subtype.as_str()) {
        return invalid(format!(
            "account type {:?} is not valid for a {}",
            a.subtype,
            a.kind.as_str()
        ));
    }
    if let Some(l) = a.credit_limit {
        if l.currency() != a.currency || l.minor() < 0 {
            return invalid("credit limit must be non-negative and in the account currency");
        }
    }
    if let Some(r) = a.interest_rate {
        if r < Decimal::ZERO || r > Decimal::from(1000) {
            return invalid("interest rate must be between 0 and 1000 percent");
        }
    }
    if let Some(ob) = a.opening_balance {
        if ob.currency() != a.currency {
            return invalid("opening balance must be in the account currency");
        }
        if a.kind == AccountKind::Liability && ob.minor() < 0 {
            return invalid("enter the amount owed as a positive number");
        }
    }
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO accounts (uuid, kind, subtype, name, currency, institution, masked_number, credit_limit_minor,
            interest_rate, notes, icon, color, group_name, include_in_budget, include_in_networth, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
        params![
            new_uuid(), a.kind.as_str(), a.subtype, name, a.currency.code(), a.institution, a.masked_number,
            a.credit_limit.map(|m| m.minor()), a.interest_rate.map(|r| r.to_string()), a.notes, a.icon, a.color,
            a.group_name, i64::from(a.include_in_budget), i64::from(a.include_in_networth), now_rfc3339()
        ],
    )
    .map_err(friendly)?;
    let id = tx.last_insert_rowid();
    if let Some(ob) = a.opening_balance.filter(|m| !m.is_zero()) {
        let date = a.opening_date.as_deref().ok_or_else(|| {
            LedgerError::Validation("opening balance needs an effective date".into())
        })?;
        let equity = system_account(&tx, "opening_equity")?;
        // asset: +b to account; liability: -owed to account. Equity takes the opposite side.
        let signed = if a.kind == AccountKind::Asset {
            ob
        } else {
            ob.checked_neg()?
        };
        let entry = NewEntry {
            date: date.into(),
            posted_date: None,
            kind: EntryKind::Opening,
            payee: None,
            memo: "Opening balance".into(),
            reference: String::new(),
            exchange_rate: None,
            classification: Classification::Personal,
            tags: vec![],
            postings: vec![
                NewPosting {
                    account_id: id,
                    amount: signed,
                    memo: String::new(),
                    status: Status::Cleared,
                },
                NewPosting {
                    account_id: equity,
                    amount: signed.checked_neg()?,
                    memo: String::new(),
                    status: Status::Cleared,
                },
            ],
        };
        post_entry_tx(&tx, &entry)?;
    }
    tx.commit()?;
    Ok(id)
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountPatch {
    pub name: Option<String>,
    pub institution: Option<String>,
    pub masked_number: Option<String>,
    pub notes: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub group_name: Option<String>,
    pub include_in_budget: Option<bool>,
    pub include_in_networth: Option<bool>,
    pub interest_rate: Option<Decimal>,
}

/// Currency, kind and balances are deliberately not editable here.
pub fn update_account(conn: &Connection, id: AccountId, p: &AccountPatch) -> Result<()> {
    let cur = get_account(conn, id)?;
    if cur.is_system {
        return Err(LedgerError::Protected(
            "system accounts cannot be edited".into(),
        ));
    }
    let name = p.name.as_deref().map(str::trim).unwrap_or(&cur.name);
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("name must be 1-120 characters");
    }
    conn.execute(
        "UPDATE accounts SET name=?2, institution=?3, masked_number=?4, notes=?5, icon=?6, color=?7, group_name=?8,
            include_in_budget=?9, include_in_networth=?10, interest_rate=?11 WHERE id=?1",
        params![
            id, name,
            p.institution.as_ref().unwrap_or(&cur.institution), p.masked_number.as_ref().unwrap_or(&cur.masked_number),
            p.notes.as_ref().unwrap_or(&cur.notes), p.icon.as_ref().unwrap_or(&cur.icon),
            p.color.as_ref().unwrap_or(&cur.color), p.group_name.as_ref().unwrap_or(&cur.group_name),
            i64::from(p.include_in_budget.unwrap_or(cur.include_in_budget)),
            i64::from(p.include_in_networth.unwrap_or(cur.include_in_networth)),
            p.interest_rate.or(cur.interest_rate).map(|r| r.to_string()),
        ],
    )
    .map_err(friendly)?;
    Ok(())
}

pub fn set_archived(conn: &Connection, id: AccountId, archived: bool) -> Result<()> {
    if get_account(conn, id)?.is_system {
        return Err(LedgerError::Protected(
            "system accounts cannot be archived".into(),
        ));
    }
    conn.execute(
        "UPDATE accounts SET is_archived = ?2 WHERE id = ?1",
        (id, i64::from(archived)),
    )?;
    Ok(())
}

// ---- categories -----------------------------------------------------------

pub fn create_category(
    conn: &Connection,
    name: &str,
    kind: AccountKind,
    parent: Option<AccountId>,
) -> Result<AccountId> {
    if !matches!(kind, AccountKind::Income | AccountKind::Expense) {
        return invalid("categories are income or expense");
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("category name must be 1-120 characters");
    }
    if let Some(p) = parent {
        let pa = get_account(conn, p)?;
        if pa.kind != kind {
            return invalid("a subcategory must have the same kind as its parent");
        }
    }
    insert_account(conn, kind, "category", name, parent, false)
}

/// Move every posting of `from` onto `into`, preserving history (each affected
/// entry gets a revision snapshot) and archiving `from`. Never deletes.
pub fn merge_categories(conn: &mut Connection, from: AccountId, into: AccountId) -> Result<usize> {
    if from == into {
        return invalid("cannot merge a category into itself");
    }
    let (a, b) = (get_account(conn, from)?, get_account(conn, into)?);
    if a.is_system || a.kind != b.kind || a.kind.is_real() || a.kind == AccountKind::Equity {
        return invalid("categories can only be merged within the same income/expense kind (system categories excluded)");
    }
    if b.is_archived {
        return invalid("target category is archived");
    }
    let tx = conn.transaction()?;
    let ids: Vec<i64> = {
        let mut stmt =
            tx.prepare("SELECT DISTINCT entry_id FROM postings WHERE account_id = ?1")?;
        let v = stmt
            .query_map([from], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        v
    };
    for id in &ids {
        let rev: i64 = tx.query_row(
            "SELECT revision FROM journal_entries WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        crate::journal::save_revision(
            &tx,
            *id,
            rev,
            &format!("category merge: {} -> {}", a.name, b.name),
        )?;
        tx.execute(
            "UPDATE journal_entries SET revision = revision + 1, updated_at = ?2 WHERE id = ?1",
            (id, now_rfc3339()),
        )?;
    }
    tx.execute(
        "UPDATE postings SET account_id = ?2 WHERE account_id = ?1",
        (from, into),
    )?;
    tx.execute(
        "UPDATE accounts SET parent_id = ?2 WHERE parent_id = ?1",
        (from, into),
    )?;
    tx.execute(
        "UPDATE payees SET default_category_id = ?2 WHERE default_category_id = ?1",
        (from, into),
    )?;
    tx.execute("UPDATE accounts SET is_archived = 1 WHERE id = ?1", [from])?;
    tx.commit()?;
    Ok(ids.len())
}

// ---- payees & tags --------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Payee {
    pub id: i64,
    pub name: String,
    pub default_category_id: Option<AccountId>,
}

pub fn list_payees(conn: &Connection) -> Result<Vec<Payee>> {
    let mut stmt = conn.prepare("SELECT id, name, default_category_id FROM payees WHERE merged_into_id IS NULL ORDER BY lower(name)")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Payee {
                id: r.get(0)?,
                name: r.get(1)?,
                default_category_id: r.get(2)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn set_payee_default_category(
    conn: &Connection,
    payee_id: i64,
    category: Option<AccountId>,
) -> Result<()> {
    if let Some(c) = category {
        if get_account(conn, c)?.kind.is_real() {
            return invalid("default category must be an income or expense category");
        }
    }
    conn.execute(
        "UPDATE payees SET default_category_id = ?2 WHERE id = ?1",
        (payee_id, category),
    )?;
    Ok(())
}

/// Merge payee `from` into `into`: entries are re-pointed (with revisions), `from` is kept as an alias.
pub fn merge_payees(conn: &mut Connection, from: i64, into: i64) -> Result<usize> {
    if from == into {
        return invalid("cannot merge a payee into itself");
    }
    let tx = conn.transaction()?;
    for id in [from, into] {
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM payees WHERE id = ?1 AND merged_into_id IS NULL",
            [id],
            |r| r.get(0),
        )?;
        if n == 0 {
            return Err(LedgerError::NotFound(format!("payee #{id}")));
        }
    }
    let ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM journal_entries WHERE payee_id = ?1")?;
        let v = stmt
            .query_map([from], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        v
    };
    for id in &ids {
        let rev: i64 = tx.query_row(
            "SELECT revision FROM journal_entries WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        crate::journal::save_revision(&tx, *id, rev, "payee merge")?;
    }
    tx.execute("UPDATE journal_entries SET payee_id = ?2, revision = revision + 1, updated_at = ?3 WHERE payee_id = ?1", (from, into, now_rfc3339()))?;
    tx.execute(
        "UPDATE payees SET merged_into_id = ?2 WHERE id = ?1",
        (from, into),
    )?;
    tx.commit()?;
    Ok(ids.len())
}

pub fn list_tags(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM tags ORDER BY name")?;
    let rows = stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<Vec<String>, _>>()?;
    Ok(rows)
}

#[doc(hidden)]
pub fn payee_key(name: &str) -> String {
    normalize_payee(name)
}

/// Extra starter categories per onboarding profile. Purely additive and
/// deletion-free: users can archive anything they do not want.
pub fn apply_profile(conn: &Connection, profile: &str) -> Result<()> {
    let (income, expense): (&[&str], &[&str]) = match profile {
        "personal" => (&[], &["Gifts and donations", "Personal care"]),
        "household" => (&[], &["Childcare", "Home maintenance", "Pets"]),
        "freelancer" => (
            &["Client payments"],
            &["Equipment", "Co-working", "Professional services"],
        ),
        "small_business" => (
            &["Product sales", "Service revenue"],
            &["Payroll and contractors", "Advertising", "Office supplies"],
        ),
        "expat" => (
            &["Foreign income"],
            &[
                "Visa and legal",
                "International transfers",
                "Remittance fees",
            ],
        ),
        other => return invalid(format!("unknown profile {other:?}")),
    };
    for n in income {
        let _ = insert_account(conn, AccountKind::Income, "category", n, None, false);
    }
    for n in expense {
        let _ = insert_account(conn, AccountKind::Expense, "category", n, None, false);
    }
    Ok(())
}
