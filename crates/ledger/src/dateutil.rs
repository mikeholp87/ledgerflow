//! Calendar-date helpers. Dates are plain calendar dates (no time zones):
//! a bill due "on the 5th" is the 5th in the user's local calendar.

use crate::error::{invalid, Result};
use time::{Date, Month};

pub fn fmt(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// `anchor` moved by `months`, keeping the anchor's day-of-month where it
/// exists and clamping to the month's last day otherwise (Jan 31 + 1 month = Feb 28/29,
/// + 2 months = Mar 31). Always computed from the anchor, so there is no drift.
pub fn add_months_clamped(anchor: Date, months: i64) -> Result<Date> {
    let total = i64::from(anchor.year()) * 12 + i64::from(u8::from(anchor.month())) - 1 + months;
    let year = i32::try_from(total.div_euclid(12)).or_else(|_| invalid("date out of range"))?;
    let month = u8::try_from(total.rem_euclid(12) + 1).or_else(|_| invalid("date out of range"))?;
    let day = anchor.day().min(days_in_month(year, month));
    let m = Month::try_from(month).or_else(|_| invalid("bad month"))?;
    Date::from_calendar_date(year, m, day).or_else(|_| invalid("date out of range"))
}

pub fn add_days(d: Date, days: i64) -> Result<Date> {
    d.checked_add(time::Duration::days(days))
        .ok_or_else(|| crate::LedgerError::Validation("date out of range".into()))
}

/// (first day, last day) of `YYYY-MM`.
pub fn month_range(ym: &str) -> Result<(String, String)> {
    let (y, m) = parse_ym(ym)?;
    Ok((
        format!("{y:04}-{m:02}-01"),
        format!("{y:04}-{m:02}-{:02}", days_in_month(y, m)),
    ))
}

pub fn parse_ym(ym: &str) -> Result<(i32, u8)> {
    let bad = || crate::LedgerError::Validation(format!("invalid month {ym:?}, expected YYYY-MM"));
    let (y, m) = ym.split_once('-').ok_or_else(bad)?;
    let (y, m): (i32, u8) = (y.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if y.to_string().len() != 4 || !(1..=12).contains(&m) || ym.len() != 7 {
        return Err(bad());
    }
    Ok((y, m))
}

pub fn ym_add(ym: &str, months: i64) -> Result<String> {
    let (y, m) = parse_ym(ym)?;
    let total = i64::from(y) * 12 + i64::from(m) - 1 + months;
    Ok(format!(
        "{:04}-{:02}",
        total.div_euclid(12),
        total.rem_euclid(12) + 1
    ))
}

/// Months from `from` to `to` inclusive, as `YYYY-MM` keys (empty when to < from).
pub fn ym_range(from: &str, to: &str) -> Result<Vec<String>> {
    let (mut cur, mut out) = (from.to_string(), vec![]);
    while cur.as_str() <= to {
        out.push(cur.clone());
        cur = ym_add(&cur, 1)?;
        if out.len() > 1200 {
            return invalid("month range too large");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn month_end_clamp_without_drift() {
        let a = date!(2026 - 01 - 31);
        let got: Vec<String> = (0..5)
            .map(|k| fmt(add_months_clamped(a, k).unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                "2026-01-31",
                "2026-02-28",
                "2026-03-31",
                "2026-04-30",
                "2026-05-31"
            ]
        );
        assert_eq!(
            fmt(add_months_clamped(date!(2024 - 01 - 31), 1).unwrap()),
            "2024-02-29"
        );
        assert_eq!(
            fmt(add_months_clamped(date!(2024 - 02 - 29), 12).unwrap()),
            "2025-02-28"
        );
        assert_eq!(
            fmt(add_months_clamped(date!(2024 - 02 - 29), 48).unwrap()),
            "2028-02-29"
        );
        assert_eq!(
            fmt(add_months_clamped(date!(2026 - 03 - 15), -3).unwrap()),
            "2025-12-15"
        );
    }

    #[test]
    fn ym_helpers() {
        assert_eq!(ym_add("2026-11", 3).unwrap(), "2027-02");
        assert_eq!(ym_add("2026-01", -1).unwrap(), "2025-12");
        assert_eq!(
            ym_range("2026-11", "2027-01").unwrap(),
            ["2026-11", "2026-12", "2027-01"]
        );
        assert_eq!(month_range("2024-02").unwrap().1, "2024-02-29");
        for bad in ["2026-13", "2026-1", "26-01", "abcd-ef", "2026-00"] {
            assert!(parse_ym(bad).is_err(), "{bad}");
        }
    }
}
