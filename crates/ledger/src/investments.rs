//! Investment tracking: securities, manual prices, buys/sells with FIFO tax lots,
//! positions with cost basis and gains, and mark-to-market.
//!
//! Ledger model. Each (brokerage account, security) pair is a *holding* carried in its
//! own asset account, so net worth, history and reports include investments with no
//! off-ledger numbers:
//!   buy   Dr holding (price x qty + fee, the fee is capitalised into the lot's cost)
//!         Cr brokerage cash
//!   sell  Dr brokerage cash (net of fee), Dr fee expense, Cr holding (its carrying value
//!         for the shares sold), and the difference to market proceeds goes to the
//!         "Valuation Adjustments" equity account.
//! Market-value changes, realised or not, therefore move net worth through the same
//! equity account as asset valuations; they are **not** posted as income, so income
//! reports are not distorted. Realised gain per lot (FIFO, net of fees) is reported
//! separately from the lot tables. Quantities are exact decimals (8 places), money is
//! integer minor units, and every rounding is half-even and explicit. Trades must be
//! entered in date order and on or after the holding's latest valuation, because
//! valuations are measured against the balance at their date.
//! Not supported: stock splits, multi-currency securities (a security's currency must equal
//! its brokerage account's), short selling, options, wash-sale rules.

use crate::accounts::{create_account, get_account, system_account, NewAccount};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::{post_entry_tx, void_entry_tx};
use crate::types::*;
use crate::valuation::{self, balance_on, valuation_account};
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::RoundingStrategy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;

const KINDS: [&str; 6] = ["stock", "etf", "fund", "bond", "crypto", "other"];

fn overflow() -> LedgerError {
    LedgerError::Validation("amount out of range".into())
}

fn parse_dec(s: &str, what: &str, max_scale: u32, max: i64) -> Result<Decimal> {
    let t = s.trim();
    // plain decimal only: no signs, exponents, separators or spaces
    let plain = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
        && !t.starts_with('.')
        && !t.ends_with('.');
    let d = Decimal::from_str(t).ok().filter(|_| plain).ok_or_else(|| {
        LedgerError::Validation(format!("{what} must be a plain number like 12.5"))
    })?;
    if d <= Decimal::ZERO {
        return invalid(format!("{what} must be greater than zero"));
    }
    if d.normalize().scale() > max_scale {
        return invalid(format!(
            "{what} can have at most {max_scale} decimal places"
        ));
    }
    if d > Decimal::from(max) {
        return invalid(format!("{what} is too large"));
    }
    Ok(d.normalize())
}
fn parse_qty(s: &str) -> Result<Decimal> {
    parse_dec(s, "quantity", 8, 1_000_000_000_000)
}
fn parse_price(s: &str) -> Result<Decimal> {
    parse_dec(s, "price", 8, 1_000_000_000)
}
fn stored(s: &str) -> Result<Decimal> {
    Decimal::from_str(s).map_err(|_| LedgerError::Validation("stored number is corrupt".into()))
}
fn to_minor(cur: Currency, d: Decimal) -> Result<i64> {
    Ok(Money::from_decimal(cur, d, RoundingPolicy::HalfEven)?.minor())
}
/// round_half_even(amount * num / den)
fn share(amount: i64, num: Decimal, den: Decimal) -> Result<i64> {
    let v = Decimal::from(amount)
        .checked_mul(num)
        .and_then(|x| x.checked_div(den))
        .ok_or_else(overflow)?;
    i64::try_from(v.round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven))
        .map_err(|_| overflow())
}

// ------------------------------------------------------------------ securities and prices

#[derive(Debug, Clone, Serialize)]
pub struct Security {
    pub id: i64,
    pub symbol: String,
    pub name: String,
    pub currency: Currency,
    pub kind: String,
}

pub fn create_security(
    conn: &Connection,
    symbol: &str,
    name: &str,
    currency: Currency,
    kind: &str,
) -> Result<i64> {
    let sym = symbol.trim().to_uppercase();
    if sym.is_empty() || sym.chars().count() > 20 || sym.chars().any(|c| c.is_whitespace()) {
        return invalid("symbol must be 1-20 characters with no spaces");
    }
    if !KINDS.contains(&kind) {
        return invalid("unknown kind of security");
    }
    if name.chars().count() > 120 {
        return invalid("name must be at most 120 characters");
    }
    conn.execute(
        "INSERT INTO securities (symbol, name, currency, kind, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![sym, name.trim(), currency.code(), kind, now_rfc3339()],
    )
    .map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            LedgerError::Validation(format!("{sym} already exists"))
        }
        other => other.into(),
    })?;
    Ok(conn.last_insert_rowid())
}

pub fn list_securities(conn: &Connection) -> Result<Vec<Security>> {
    let mut stmt =
        conn.prepare("SELECT id, symbol, name, currency, kind FROM securities ORDER BY symbol")?;
    let raw: Vec<(i64, String, String, String, String)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, symbol, name, cur, kind)| {
            Ok(Security {
                id,
                symbol,
                name,
                currency: Currency::new(&cur)?,
                kind,
            })
        })
        .collect()
}

fn security(conn: &Connection, id: i64) -> Result<Security> {
    list_securities(conn)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| LedgerError::NotFound(format!("security #{id}")))
}

pub fn set_price(conn: &Connection, security_id: i64, date: &str, price: &str) -> Result<()> {
    security(conn, security_id)?;
    let d = check_date(date)?;
    let p = parse_price(price)?;
    conn.execute(
        "INSERT INTO security_prices (security_id, price_date, price) VALUES (?1,?2,?3)
         ON CONFLICT(security_id, price_date) DO UPDATE SET price = excluded.price",
        params![security_id, d, p.to_string()],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct PricePoint {
    pub date: String,
    pub price: String,
}

pub fn list_prices(conn: &Connection, security_id: i64) -> Result<Vec<PricePoint>> {
    let mut stmt = conn.prepare("SELECT price_date, price FROM security_prices WHERE security_id = ?1 ORDER BY price_date DESC LIMIT 500")?;
    let rows = stmt
        .query_map([security_id], |r| {
            Ok(PricePoint {
                date: r.get(0)?,
                price: r.get(1)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

fn latest_price(
    conn: &Connection,
    security_id: i64,
    as_of: &str,
) -> Result<Option<(Decimal, String)>> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT price, price_date FROM security_prices WHERE security_id = ?1 AND price_date <= ?2 ORDER BY price_date DESC LIMIT 1",
            params![security_id, as_of],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    row.map(|(p, d)| Ok((stored(&p)?, d))).transpose()
}

// ------------------------------------------------------------------ holdings and trades

struct Holding {
    id: i64,
    account: AccountId,
}

fn ensure_holding(conn: &mut Connection, brokerage: AccountId, sec: &Security) -> Result<Holding> {
    let b = get_account(conn, brokerage)?;
    if b.kind != AccountKind::Asset || b.is_archived {
        return invalid("trade from an open asset account (your brokerage or cash account)");
    }
    if b.currency != Some(sec.currency) {
        return invalid(format!(
            "{} trades in {}, but \"{}\" holds {}",
            sec.symbol,
            sec.currency,
            b.name,
            b.currency.map_or("?".into(), |c| c.code().to_string())
        ));
    }
    let is_holding: i64 = conn.query_row(
        "SELECT count(*) FROM holdings WHERE holding_account_id = ?1",
        [brokerage],
        |r| r.get(0),
    )?;
    if is_holding > 0 {
        return invalid("choose the brokerage or cash account, not a holding account");
    }
    if let Some((id, account)) = conn
        .query_row(
            "SELECT id, holding_account_id FROM holdings WHERE brokerage_account_id = ?1 AND security_id = ?2",
            params![brokerage, sec.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    {
        return Ok(Holding { id, account });
    }
    let account = create_account(
        conn,
        &NewAccount {
            name: format!("{} ({})", sec.symbol, b.name),
            kind: AccountKind::Asset,
            subtype: "investment".into(),
            currency: sec.currency,
            institution: b.institution.clone(),
            masked_number: String::new(),
            credit_limit: None,
            interest_rate: None,
            notes: format!(
                "Holding of {} carried at market value. Created by investment tracking.",
                sec.symbol
            ),
            icon: String::new(),
            color: String::new(),
            group_name: b.name.clone(),
            include_in_budget: false,
            include_in_networth: true,
            opening_balance: None,
            opening_date: None,
        },
    )?;
    conn.execute(
        "INSERT INTO holdings (brokerage_account_id, security_id, holding_account_id, created_at) VALUES (?1,?2,?3,?4)",
        params![brokerage, sec.id, account, now_rfc3339()],
    )?;
    Ok(Holding {
        id: conn.last_insert_rowid(),
        account,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct TradeRequest {
    pub brokerage_account_id: AccountId,
    pub security_id: i64,
    pub date: String,
    /// Decimal string, up to 8 places.
    pub quantity: String,
    /// Price per unit, decimal string, up to 8 places.
    pub price: String,
    #[serde(default)]
    pub fee: Option<Money>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TradeResult {
    pub txn_id: i64,
    pub entry_id: EntryId,
    pub gross: Money,
    /// Buy: what left the cash account (gross + fee). Sell: what arrived (gross - fee).
    pub cash: Money,
    /// Sells only: FIFO realised gain net of the fee.
    pub realized_gain: Option<Money>,
}

fn open_lots(conn: &Connection, holding: i64) -> Result<Vec<(i64, String, Decimal, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT id, acquired_date, quantity_remaining, cost_remaining_minor FROM investment_lots
         WHERE holding_id = ?1 AND is_open = 1 ORDER BY acquired_date, id",
    )?;
    let raw: Vec<(i64, String, String, i64)> = stmt
        .query_map([holding], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, d, q, c)| Ok((id, d, stored(&q)?, c)))
        .collect()
}

fn check_order(conn: &Connection, h: &Holding, date: &str) -> Result<()> {
    let last_trade: Option<String> = conn
        .query_row(
            "SELECT MAX(trade_date) FROM investment_txns WHERE holding_id = ?1 AND voided = 0",
            [h.id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if last_trade.as_deref().is_some_and(|l| date < l) {
        return invalid(format!(
            "this holding already has a trade dated {}; enter trades in date order",
            last_trade.unwrap_or_default()
        ));
    }
    let last_val: Option<String> = conn
        .query_row("SELECT MAX(valuation_date) FROM account_valuations WHERE account_id = ?1 AND voided = 0", [h.account], |r| r.get(0))
        .optional()?
        .flatten();
    if last_val.as_deref().is_some_and(|l| date < l) {
        return invalid(format!("a value was already recorded on {}; date trades on or after it (or void that valuation first)", last_val.unwrap_or_default()));
    }
    Ok(())
}

fn memo(kind: &str, sec: &Security, qty: Decimal, price: Decimal, note: &str) -> String {
    let base = format!("{kind} {qty} {} @ {price}", sec.symbol);
    if note.trim().is_empty() {
        base
    } else {
        format!("{base} ({})", note.trim())
    }
}

pub fn buy(conn: &mut Connection, r: &TradeRequest) -> Result<TradeResult> {
    let sec = security(conn, r.security_id)?;
    let (qty, price) = (parse_qty(&r.quantity)?, parse_price(&r.price)?);
    let date = check_date(&r.date)?;
    let cur = sec.currency;
    let fee = r.fee.unwrap_or(Money::zero(cur));
    if fee.currency() != cur || fee.minor() < 0 {
        return invalid(format!("the fee must be in {cur} and not negative"));
    }
    let gross = to_minor(cur, qty.checked_mul(price).ok_or_else(overflow)?)?;
    if gross <= 0 {
        return invalid("the purchase rounds to zero; check the quantity and price");
    }
    let total = gross.checked_add(fee.minor()).ok_or_else(overflow)?;
    let h = ensure_holding(conn, r.brokerage_account_id, &sec)?;
    check_order(conn, &h, &date)?;
    let tx = conn.transaction()?;
    let entry_id = post_entry_tx(
        &tx,
        &NewEntry {
            date: date.clone(),
            posted_date: None,
            kind: EntryKind::Transfer,
            payee: None,
            memo: memo("Buy", &sec, qty, price, &r.note),
            reference: String::new(),
            exchange_rate: None,
            classification: Classification::Personal,
            tags: vec![],
            postings: vec![
                NewPosting {
                    account_id: h.account,
                    amount: Money::new(cur, total),
                    memo: String::new(),
                    status: Status::Cleared,
                },
                NewPosting {
                    account_id: r.brokerage_account_id,
                    amount: Money::new(cur, -total),
                    memo: String::new(),
                    status: Status::Cleared,
                },
            ],
        },
    )?;
    tx.execute(
        "INSERT INTO investment_txns (holding_id, kind, trade_date, quantity, price, fee_minor, gross_minor, entry_id, note, created_at)
         VALUES (?1,'buy',?2,?3,?4,?5,?6,?7,?8,?9)",
        params![h.id, date, qty.to_string(), price.to_string(), fee.minor(), gross, entry_id, r.note.trim(), now_rfc3339()],
    )?;
    let txn_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO investment_lots (holding_id, buy_txn_id, acquired_date, quantity, quantity_remaining, cost_minor, cost_remaining_minor)
         VALUES (?1,?2,?3,?4,?4,?5,?5)",
        params![h.id, txn_id, date, qty.to_string(), total],
    )?;
    tx.commit()?;
    Ok(TradeResult {
        txn_id,
        entry_id,
        gross: Money::new(cur, gross),
        cash: Money::new(cur, total),
        realized_gain: None,
    })
}

pub fn sell(conn: &mut Connection, r: &TradeRequest) -> Result<TradeResult> {
    let sec = security(conn, r.security_id)?;
    let (qty, price) = (parse_qty(&r.quantity)?, parse_price(&r.price)?);
    let date = check_date(&r.date)?;
    let cur = sec.currency;
    let fee = r.fee.unwrap_or(Money::zero(cur));
    if fee.currency() != cur || fee.minor() < 0 {
        return invalid(format!("the fee must be in {cur} and not negative"));
    }
    let gross = to_minor(cur, qty.checked_mul(price).ok_or_else(overflow)?)?;
    if gross <= 0 || fee.minor() > gross {
        return invalid("the sale must be worth more than its fee");
    }
    let net = gross - fee.minor();
    let h = ensure_holding(conn, r.brokerage_account_id, &sec)?;
    check_order(conn, &h, &date)?;
    let lots = open_lots(conn, h.id)?;
    let held = lots
        .iter()
        .try_fold(Decimal::ZERO, |a, l| a.checked_add(l.2))
        .ok_or_else(overflow)?;
    if qty > held {
        return invalid(format!(
            "you hold {held} {} but are selling {qty}",
            sec.symbol
        ));
    }
    let carrying_total = balance_on(conn, h.account, &date)?;
    let carrying_removed = if qty == held {
        carrying_total
    } else {
        share(carrying_total, qty, held)?
    };
    let diff = gross - carrying_removed;
    let fees_acct = system_account(conn, "interest_fees")?;
    let equity = valuation_account(conn)?;

    let tx = conn.transaction()?;
    let mut postings = vec![];
    let mut push = |account_id: AccountId, minor: i64| {
        if minor != 0 {
            postings.push(NewPosting {
                account_id,
                amount: Money::new(cur, minor),
                memo: String::new(),
                status: Status::Cleared,
            });
        }
    };
    push(h.account, -carrying_removed);
    push(r.brokerage_account_id, net);
    push(fees_acct, fee.minor());
    push(equity, -diff);
    let entry_id = post_entry_tx(
        &tx,
        &NewEntry {
            date: date.clone(),
            posted_date: None,
            kind: EntryKind::Transfer,
            payee: None,
            memo: memo("Sell", &sec, qty, price, &r.note),
            reference: String::new(),
            exchange_rate: None,
            classification: Classification::Personal,
            tags: vec![],
            postings,
        },
    )?;
    tx.execute(
        "INSERT INTO investment_txns (holding_id, kind, trade_date, quantity, price, fee_minor, gross_minor, entry_id, note, created_at)
         VALUES (?1,'sell',?2,?3,?4,?5,?6,?7,?8,?9)",
        params![h.id, date, qty.to_string(), price.to_string(), fee.minor(), gross, entry_id, r.note.trim(), now_rfc3339()],
    )?;
    let txn_id = tx.last_insert_rowid();

    // FIFO disposal; proceeds are split by quantity, the last piece takes the remainder.
    let (mut left, mut proceeds_left, mut realized) = (qty, net, 0i64);
    for (lot_id, _, remaining, cost_rem) in lots {
        if left.is_zero() {
            break;
        }
        let take = left.min(remaining);
        let cost = if take == remaining {
            cost_rem
        } else {
            share(cost_rem, take, remaining)?
        };
        let proceeds = if take == left {
            proceeds_left
        } else {
            share(net, take, qty)?.min(proceeds_left)
        };
        let new_rem = remaining - take;
        tx.execute(
            "UPDATE investment_lots SET quantity_remaining = ?2, cost_remaining_minor = ?3, is_open = ?4 WHERE id = ?1",
            params![lot_id, new_rem.normalize().to_string(), cost_rem - cost, i64::from(!new_rem.is_zero())],
        )?;
        tx.execute(
            "INSERT INTO lot_disposals (lot_id, sell_txn_id, quantity, cost_minor, proceeds_minor) VALUES (?1,?2,?3,?4,?5)",
            params![lot_id, txn_id, take.normalize().to_string(), cost, proceeds],
        )?;
        realized += proceeds - cost;
        proceeds_left -= proceeds;
        left -= take;
    }
    tx.commit()?;
    Ok(TradeResult {
        txn_id,
        entry_id,
        gross: Money::new(cur, gross),
        cash: Money::new(cur, net),
        realized_gain: Some(Money::new(cur, realized)),
    })
}

/// Undo the most recent trade of a holding (its ledger entry is reversed, not deleted).
pub fn void_last_trade(conn: &mut Connection, txn_id: i64, reason: &str) -> Result<()> {
    if reason.trim().is_empty() {
        return invalid("give a reason; it is recorded in the audit log");
    }
    let (holding, kind, date, entry, voided, created): (i64, String, String, EntryId, i64, String) = conn
        .query_row(
            "SELECT holding_id, kind, trade_date, entry_id, voided, created_at FROM investment_txns WHERE id = ?1",
            [txn_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("trade #{txn_id}")))?;
    if voided != 0 {
        return invalid("this trade was already voided");
    }
    let latest: i64 = conn.query_row(
        "SELECT id FROM investment_txns WHERE holding_id = ?1 AND voided = 0 ORDER BY trade_date DESC, id DESC LIMIT 1",
        [holding],
        |r| r.get(0),
    )?;
    if latest != txn_id {
        return invalid(
            "only the most recent trade of a holding can be voided; void the later ones first",
        );
    }
    let account: AccountId = conn.query_row(
        "SELECT holding_account_id FROM holdings WHERE id = ?1",
        [holding],
        |r| r.get(0),
    )?;
    let later_vals: i64 = conn.query_row(
        "SELECT count(*) FROM account_valuations WHERE account_id = ?1 AND voided = 0 AND created_at >= ?2",
        params![account, created],
        |r| r.get(0),
    )?;
    if later_vals > 0 {
        return invalid("a value was recorded after this trade; void that valuation first");
    }
    let tx = conn.transaction()?;
    void_entry_tx(&tx, entry, &format!("trade voided: {}", reason.trim()))?;
    if kind == "buy" {
        tx.execute(
            "DELETE FROM investment_lots WHERE buy_txn_id = ?1",
            [txn_id],
        )?;
    } else {
        let mut stmt = tx.prepare(
            "SELECT lot_id, quantity, cost_minor FROM lot_disposals WHERE sell_txn_id = ?1",
        )?;
        let ds: Vec<(i64, String, i64)> = stmt
            .query_map([txn_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        drop(stmt);
        for (lot, q, cost) in ds {
            let (rem, crem): (String, i64) = tx.query_row("SELECT quantity_remaining, cost_remaining_minor FROM investment_lots WHERE id = ?1", [lot], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let back = stored(&rem)? + stored(&q)?;
            tx.execute(
                "UPDATE investment_lots SET quantity_remaining = ?2, cost_remaining_minor = ?3, is_open = 1 WHERE id = ?1",
                params![lot, back.normalize().to_string(), crem + cost],
            )?;
        }
        tx.execute("DELETE FROM lot_disposals WHERE sell_txn_id = ?1", [txn_id])?;
    }
    tx.execute(
        "UPDATE investment_txns SET voided = 1 WHERE id = ?1",
        [txn_id],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1,'trade_voided',?2)",
        params![
            now_rfc3339(),
            format!(
                "{kind} on {date}, trade #{txn_id}. Reason: {}",
                reason.trim()
            )
        ],
    )?;
    tx.commit()?;
    Ok(())
}

// ------------------------------------------------------------------ positions

#[derive(Debug, Clone, Serialize)]
pub struct Position {
    pub holding_id: i64,
    pub brokerage_account_id: AccountId,
    pub brokerage_name: String,
    pub holding_account_id: AccountId,
    pub security_id: i64,
    pub symbol: String,
    pub name: String,
    pub kind: String,
    pub currency: Currency,
    pub quantity: String,
    pub cost_basis: Money,
    pub price: Option<String>,
    pub price_date: Option<String>,
    pub market_value: Option<Money>,
    pub unrealized: Option<Money>,
    /// Percent gain on cost, one decimal place.
    pub unrealized_pct: Option<String>,
    /// What the ledger currently carries this holding at.
    pub book_value: Money,
    /// The ledger carrying value differs from market value: press "Update values".
    pub needs_refresh: bool,
    pub realized: Money,
    pub closed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrencyTotals {
    pub currency: Currency,
    pub cost_basis: Money,
    pub market_value: Money,
    pub unrealized: Money,
    pub realized: Money,
    /// Positions with no price, left out of market value.
    pub unpriced: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Allocation {
    pub kind: String,
    pub currency: Currency,
    pub value: Money,
    pub pct: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct YearGain {
    pub year: String,
    pub realized: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Portfolio {
    pub as_of: String,
    pub positions: Vec<Position>,
    pub totals: Vec<CurrencyTotals>,
    pub allocation: Vec<Allocation>,
    pub realized_by_year: Vec<YearGain>,
}

fn pct1(num: i128, den: i128) -> String {
    if den == 0 {
        return "0.0".into();
    }
    // per-mille rounded half away from zero
    let scaled = num * 10_000 / den;
    let tenths = if scaled >= 0 {
        (scaled + 5) / 10
    } else {
        (scaled - 5) / 10
    };
    let (sign, a) = if tenths < 0 {
        ("-", -tenths)
    } else {
        ("", tenths)
    };
    format!("{sign}{}.{}", a / 10, a % 10)
}

pub fn portfolio(conn: &Connection, as_of: &str) -> Result<Portfolio> {
    let as_of = check_date(as_of)?;
    let mut stmt = conn.prepare(
        "SELECT h.id, h.brokerage_account_id, b.name, h.holding_account_id, s.id, s.symbol, s.name, s.kind, s.currency
         FROM holdings h JOIN accounts b ON b.id = h.brokerage_account_id JOIN securities s ON s.id = h.security_id
         ORDER BY s.symbol, b.name",
    )?;
    // holding id, brokerage id, brokerage name, holding account, security id, symbol, name, kind, currency
    #[allow(clippy::type_complexity)]
    let hs: Vec<(i64, i64, String, i64, i64, String, String, String, String)> = stmt
        .query_map([], |r| {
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
    drop(stmt);
    let mut positions = vec![];
    for (hid, bid, bname, acct, sid, symbol, name, kind, cur) in hs {
        let cur = Currency::new(&cur)?;
        let lots = open_lots(conn, hid)?;
        let qty = lots
            .iter()
            .try_fold(Decimal::ZERO, |a, l| a.checked_add(l.2))
            .ok_or_else(overflow)?;
        let cost: i64 = lots.iter().map(|l| l.3).sum();
        let ntx: i64 = conn.query_row(
            "SELECT count(*) FROM investment_txns WHERE holding_id = ?1 AND voided = 0",
            [hid],
            |r| r.get(0),
        )?;
        if ntx == 0 {
            continue;
        }
        let realized: i64 = conn.query_row(
            "SELECT COALESCE(SUM(d.proceeds_minor - d.cost_minor), 0) FROM lot_disposals d JOIN investment_txns t ON t.id = d.sell_txn_id
             WHERE t.holding_id = ?1 AND t.voided = 0 AND t.trade_date <= ?2",
            params![hid, as_of],
            |r| r.get(0),
        )?;
        let px = latest_price(conn, sid, &as_of)?;
        let market = match (&px, qty.is_zero()) {
            (_, true) => Some(0),
            (Some((p, _)), false) => {
                Some(to_minor(cur, qty.checked_mul(*p).ok_or_else(overflow)?)?)
            }
            _ => None,
        };
        let book = balance_on(conn, acct, &as_of)?;
        positions.push(Position {
            holding_id: hid,
            brokerage_account_id: bid,
            brokerage_name: bname,
            holding_account_id: acct,
            security_id: sid,
            symbol,
            name,
            kind,
            currency: cur,
            quantity: qty.normalize().to_string(),
            cost_basis: Money::new(cur, cost),
            price: px.as_ref().map(|p| p.0.to_string()),
            price_date: px.as_ref().map(|p| p.1.clone()),
            market_value: market.map(|m| Money::new(cur, m)),
            unrealized: market.map(|m| Money::new(cur, m - cost)),
            unrealized_pct: market
                .filter(|_| cost > 0)
                .map(|m| pct1(i128::from(m - cost), i128::from(cost))),
            book_value: Money::new(cur, book),
            needs_refresh: market.is_some_and(|m| m != book),
            realized: Money::new(cur, realized),
            closed: qty.is_zero(),
        });
    }
    let mut totals: BTreeMap<Currency, (i64, i64, i64, u32)> = BTreeMap::new();
    let mut kinds: BTreeMap<(String, Currency), i64> = BTreeMap::new();
    for p in &positions {
        let t = totals.entry(p.currency).or_default();
        t.0 += p.cost_basis.minor();
        t.2 += p.realized.minor();
        match p.market_value {
            Some(m) if !p.closed => {
                t.1 += m.minor();
                *kinds.entry((p.kind.clone(), p.currency)).or_default() += m.minor();
            }
            None => t.3 += 1,
            _ => {}
        }
    }
    let priced: BTreeMap<Currency, i64> = totals.iter().map(|(c, t)| (*c, t.1)).collect();
    let allocation = kinds
        .into_iter()
        .map(|((kind, currency), v)| Allocation {
            kind,
            currency,
            value: Money::new(currency, v),
            pct: pct1(
                i128::from(v),
                i128::from(priced.get(&currency).copied().unwrap_or(0)),
            ),
        })
        .collect();
    let mut years: BTreeMap<(String, Currency), i64> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT substr(t.trade_date, 1, 4), s.currency, SUM(d.proceeds_minor - d.cost_minor)
         FROM lot_disposals d JOIN investment_txns t ON t.id = d.sell_txn_id
           JOIN holdings h ON h.id = t.holding_id JOIN securities s ON s.id = h.security_id
         WHERE t.voided = 0 AND t.trade_date <= ?1 GROUP BY 1, 2 ORDER BY 1 DESC",
    )?;
    let ys: Vec<(String, String, i64)> = stmt
        .query_map([&as_of], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (y, c, g) in ys {
        *years.entry((y, Currency::new(&c)?)).or_default() += g;
    }
    Ok(Portfolio {
        as_of,
        positions,
        totals: totals
            .into_iter()
            .map(|(c, (cost, market, realized, unpriced))| CurrencyTotals {
                currency: c,
                cost_basis: Money::new(c, cost),
                market_value: Money::new(c, market),
                unrealized: Money::new(c, market - cost),
                realized: Money::new(c, realized),
                unpriced,
            })
            .collect(),
        allocation,
        realized_by_year: years
            .into_iter()
            .rev()
            .map(|((y, c), g)| YearGain {
                year: y,
                realized: Money::new(c, g),
            })
            .collect(),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Trade {
    pub id: i64,
    pub holding_id: i64,
    pub symbol: String,
    pub brokerage_name: String,
    pub kind: String,
    pub date: String,
    pub quantity: String,
    pub price: String,
    pub fee: Money,
    pub gross: Money,
    pub entry_id: EntryId,
    pub note: String,
    pub voided: bool,
    pub realized_gain: Option<Money>,
}

pub fn trades(conn: &Connection, holding_id: Option<i64>) -> Result<Vec<Trade>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.holding_id, s.symbol, b.name, t.kind, t.trade_date, t.quantity, t.price, t.fee_minor, t.gross_minor, s.currency,
                t.entry_id, t.note, t.voided,
                (SELECT SUM(d.proceeds_minor - d.cost_minor) FROM lot_disposals d WHERE d.sell_txn_id = t.id)
         FROM investment_txns t JOIN holdings h ON h.id = t.holding_id JOIN securities s ON s.id = h.security_id
           JOIN accounts b ON b.id = h.brokerage_account_id
         WHERE (?1 IS NULL OR t.holding_id = ?1) ORDER BY t.trade_date DESC, t.id DESC LIMIT 500",
    )?;
    let raw = stmt
        .query_map([holding_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, String>(10)?,
                r.get::<_, i64>(11)?,
                r.get::<_, String>(12)?,
                r.get::<_, i64>(13)?,
                r.get::<_, Option<i64>>(14)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    raw.into_iter()
        .map(
            |(
                id,
                holding_id,
                symbol,
                brokerage_name,
                kind,
                date,
                quantity,
                price,
                fee,
                gross,
                cur,
                entry_id,
                note,
                voided,
                gain,
            )| {
                let c = Currency::new(&cur)?;
                Ok(Trade {
                    id,
                    holding_id,
                    symbol,
                    brokerage_name,
                    kind,
                    date,
                    quantity,
                    price,
                    fee: Money::new(c, fee),
                    gross: Money::new(c, gross),
                    entry_id,
                    note,
                    voided: voided != 0,
                    realized_gain: gain.map(|g| Money::new(c, g)),
                })
            },
        )
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct MarkResult {
    pub symbol: String,
    pub holding_account_id: AccountId,
    pub from: Money,
    pub to: Money,
}

/// Record each priced holding's market value as of `as_of` (one valuation adjustment
/// per holding whose carrying value differs). Holdings without a price are skipped.
pub fn mark_to_market(conn: &mut Connection, as_of: &str) -> Result<Vec<MarkResult>> {
    let as_of = check_date(as_of)?;
    let p = portfolio(conn, &as_of)?;
    let mut out = vec![];
    for pos in p.positions.iter().filter(|p| !p.closed && p.needs_refresh) {
        let Some(value) = pos.market_value else {
            continue;
        };
        valuation::record(
            conn,
            pos.holding_account_id,
            &as_of,
            value,
            &format!("{} price update", pos.symbol),
        )
        .map_err(|e| match e {
            LedgerError::Validation(m) => LedgerError::Validation(format!("{}: {m}", pos.symbol)),
            other => other,
        })?;
        out.push(MarkResult {
            symbol: pos.symbol.clone(),
            holding_account_id: pos.holding_account_id,
            from: pos.book_value,
            to: value,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct LotRow {
    pub id: i64,
    pub symbol: String,
    pub acquired_date: String,
    pub quantity: String,
    pub quantity_remaining: String,
    pub cost_remaining: Money,
}

/// Open tax lots (first in, first out order) for a holding.
pub fn lots(conn: &Connection, holding_id: i64) -> Result<Vec<LotRow>> {
    let (symbol, cur): (String, String) = conn
        .query_row("SELECT s.symbol, s.currency FROM holdings h JOIN securities s ON s.id = h.security_id WHERE h.id = ?1", [holding_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("holding #{holding_id}")))?;
    let c = Currency::new(&cur)?;
    let mut stmt = conn.prepare(
        "SELECT id, acquired_date, quantity, quantity_remaining, cost_remaining_minor FROM investment_lots
         WHERE holding_id = ?1 AND is_open = 1 ORDER BY acquired_date, id",
    )?;
    let rows = stmt
        .query_map([holding_id], |r| {
            Ok(LotRow {
                id: r.get(0)?,
                symbol: symbol.clone(),
                acquired_date: r.get(1)?,
                quantity: r.get(2)?,
                quantity_remaining: r.get(3)?,
                cost_remaining: Money::new(c, r.get(4)?),
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}
