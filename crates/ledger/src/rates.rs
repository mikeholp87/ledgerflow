//! Exchange-rate storage and lookup. Missing rates are reported, never guessed:
//! no 1:1 fallback and no zero valuation.

use crate::error::{invalid, Result};
use crate::types::check_date;
use database::now_rfc3339;
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::{Connection, OptionalExtension};
use std::str::FromStr;

/// 1 `base` = `rate` `quote`, effective on `date`.
pub fn set_rate(
    conn: &Connection,
    base: Currency,
    quote: Currency,
    rate: Decimal,
    date: &str,
    source: &str,
) -> Result<()> {
    if base == quote {
        return invalid("base and quote currencies must differ");
    }
    if rate <= Decimal::ZERO {
        return Err(finance_core::MoneyError::InvalidRate.into());
    }
    let date = check_date(date)?;
    conn.execute(
        "INSERT INTO exchange_rates (base, quote, rate, rate_date, source, created_at) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT (base, quote, rate_date, source) DO UPDATE SET rate = excluded.rate",
        (base.code(), quote.code(), rate.to_string(), date, source, now_rfc3339()),
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct RateInfo {
    pub rate: Decimal,
    pub rate_date: String,
    pub inverted: bool,
}

/// Latest stored rate on or before `date`; tries the direct pair, then the inverse.
/// Same-currency returns exactly 1. No triangulation.
pub fn rate_on(
    conn: &Connection,
    from: Currency,
    to: Currency,
    date: &str,
) -> Result<Option<RateInfo>> {
    if from == to {
        return Ok(Some(RateInfo {
            rate: Decimal::ONE,
            rate_date: date.to_string(),
            inverted: false,
        }));
    }
    let q = |base: Currency, quote: Currency| -> Result<Option<(Decimal, String)>> {
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT rate, rate_date FROM exchange_rates WHERE base=?1 AND quote=?2 AND rate_date <= ?3
                 ORDER BY rate_date DESC, id DESC LIMIT 1",
                (base.code(), quote.code(), date),
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(r, d)| Decimal::from_str(&r).ok().map(|r| (r, d))))
    };
    let direct = q(from, to)?;
    let inverse = q(to, from)?;
    // Prefer whichever is more recent.
    Ok(match (direct, inverse) {
        (Some((r, d)), Some((_, d2))) if d >= d2 => Some(RateInfo {
            rate: r,
            rate_date: d,
            inverted: false,
        }),
        (Some((r, d)), None) => Some(RateInfo {
            rate: r,
            rate_date: d,
            inverted: false,
        }),
        (_, Some((r, d))) => Decimal::ONE.checked_div(r).map(|inv| RateInfo {
            rate: inv,
            rate_date: d,
            inverted: true,
        }),
        (None, None) => None,
    })
}

/// Convert using the rate in effect on `date`. `None` means no rate exists.
pub fn convert(
    conn: &Connection,
    m: Money,
    to: Currency,
    date: &str,
    policy: RoundingPolicy,
) -> Result<Option<Money>> {
    match rate_on(conn, m.currency(), to, date)? {
        Some(r) => Ok(Some(m.convert(to, r.rate, policy)?)),
        None => Ok(None),
    }
}
