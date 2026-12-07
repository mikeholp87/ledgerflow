use finance_core::{Currency, Money};
use serde::{Deserialize, Serialize};
use time::{Date, Month};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AmountStyle {
    /// `1,234.56`
    #[default]
    Dot,
    /// `1.234,56`
    Comma,
    /// Decide from the text; ambiguous input such as `1,234` is rejected.
    Auto,
}

/// Parse a statement amount exactly. Accepts `-12.34`, `(12.34)`, `12.34-`,
/// currency symbols/codes and thousands separators. Never rounds.
pub fn parse_amount(cur: Currency, raw: &str, style: AmountStyle) -> Result<Money, String> {
    let mut s: String = raw
        .replace('\u{2212}', "-")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\'' && *c != '\u{2019}')
        .collect();
    if s.is_empty() {
        return Err("empty amount".into());
    }
    let mut neg = false;
    if let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        neg = true;
        s = inner.to_string();
    }
    let s = s.trim_matches(|c: char| c.is_alphabetic() || "$€£฿¥₹".contains(c));
    let (mut body, mut sign_neg) = (s, false);
    if let Some(r) = body.strip_prefix('-') {
        body = r;
        sign_neg = true;
    } else if let Some(r) = body.strip_prefix('+') {
        body = r;
    }
    if let Some(r) = body.strip_suffix('-') {
        body = r;
        sign_neg = true;
    }
    neg ^= sign_neg;
    if body.is_empty()
        || !body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return Err(format!("not a number: {raw:?}"));
    }
    let (dots, commas) = (body.matches('.').count(), body.matches(',').count());
    let norm: String = match style {
        AmountStyle::Dot => {
            if dots > 1 {
                return Err(format!("not a number: {raw:?}"));
            }
            body.replace(',', "")
        }
        AmountStyle::Comma => {
            if commas > 1 {
                return Err(format!("not a number: {raw:?}"));
            }
            body.replace('.', "").replace(',', ".")
        }
        AmountStyle::Auto => {
            let (ld, lc) = (body.rfind('.'), body.rfind(','));
            match (ld, lc) {
                (Some(d), Some(c)) if d > c => body.replace(',', ""),
                (Some(_), Some(_)) => body.replace('.', "").replace(',', "."),
                (Some(_), None) if dots > 1 => body.replace('.', ""),
                (None, Some(_)) if commas > 1 => body.replace(',', ""),
                (None, Some(c)) => {
                    if body.len() - c - 1 == 3 {
                        return Err(format!(
                            "ambiguous amount {raw:?}; choose the decimal separator"
                        ));
                    }
                    body.replace(',', ".")
                }
                _ => body.to_string(),
            }
        }
    };
    if norm.starts_with('.') || norm.ends_with('.') || norm.matches('.').count() > 1 {
        return Err(format!("not a number: {raw:?}"));
    }
    let signed = if neg { format!("-{norm}") } else { norm };
    Money::parse(cur, &signed).map_err(|e| format!("{e} ({raw:?})"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    Ymd,
    #[default]
    Mdy,
    Dmy,
}

fn month_from_name(t: &str) -> Option<u8> {
    let l = t.to_ascii_lowercase();
    let k = l.get(..3)?;
    [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| *m == k)
    .and_then(|i| u8::try_from(i + 1).ok())
}

fn year_of(t: &str) -> Option<i32> {
    let n: i32 = t.parse().ok()?;
    match t.len() {
        4 => Some(n),
        2 => Some(if n < 70 { 2000 + n } else { 1900 + n }),
        _ => None,
    }
}

/// Parse a date to `YYYY-MM-DD`. ISO (`2024-01-31`, `20240131`) is always
/// recognised; otherwise numeric parts follow `fmt` and month names work anywhere.
/// Time-of-day and time zones are ignored (dates here carry no time zone).
pub fn parse_date(raw: &str, fmt: DateFormat) -> Result<String, String> {
    let fail = || format!("invalid date {raw:?}");
    let num = |x: &str| x.parse::<u8>().map_err(|_| fail());
    let t = raw.trim();
    // ISO date-time: drop the time part ("2024-01-31T10:22:33Z").
    let t = match t.split_once('T') {
        Some((d, rest))
            if d.ends_with(|c: char| c.is_ascii_digit())
                && rest.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            d
        }
        _ => t,
    };
    let lead: String = t.chars().take_while(char::is_ascii_digit).collect();
    let (y, m, d) = if lead.len() >= 8 {
        (
            year_of(lead.get(0..4).ok_or_else(fail)?).ok_or_else(fail)?,
            num(lead.get(4..6).ok_or_else(fail)?)?,
            num(lead.get(6..8).ok_or_else(fail)?)?,
        )
    } else {
        let toks: Vec<&str> = t
            .split(|c: char| !c.is_alphanumeric())
            .filter(|x| !x.is_empty())
            .collect();
        let [a, b, c, ..] = toks.as_slice() else {
            return Err(fail());
        };
        let alpha = |x: &str| x.chars().all(char::is_alphabetic);
        if alpha(a) || alpha(b) || alpha(c) {
            // Month name somewhere: the other two are day and year.
            let (name, p, q) = if alpha(a) {
                (a, b, c)
            } else if alpha(b) {
                (b, a, c)
            } else {
                (c, a, b)
            };
            let month = month_from_name(name).ok_or_else(fail)?;
            let (day, year) = if p.len() == 4 { (q, p) } else { (p, q) };
            (year_of(year).ok_or_else(fail)?, month, num(day)?)
        } else {
            let (ys, ms, ds) = if a.len() == 4 || fmt == DateFormat::Ymd {
                (a, b, c)
            } else if fmt == DateFormat::Mdy {
                (c, a, b)
            } else {
                (c, b, a)
            };
            (year_of(ys).ok_or_else(fail)?, num(ms)?, num(ds)?)
        }
    };
    let month = Month::try_from(m).map_err(|_| fail())?;
    let date = Date::from_calendar_date(y, month, d).map_err(|_| fail())?;
    if !(1970..=2100).contains(&date.year()) {
        return Err(format!("date out of supported range: {raw:?}"));
    }
    Ok(format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn usd() -> Currency {
        Currency::new("USD").unwrap()
    }
    fn amt(s: &str, st: AmountStyle) -> Result<i64, String> {
        parse_amount(usd(), s, st).map(|m| m.minor())
    }
    #[test]
    fn amount_forms() {
        assert_eq!(amt("1,234.56", AmountStyle::Dot), Ok(123_456));
        assert_eq!(amt("-12.30", AmountStyle::Dot), Ok(-1230));
        assert_eq!(amt("(12.30)", AmountStyle::Dot), Ok(-1230));
        assert_eq!(amt("12.30-", AmountStyle::Dot), Ok(-1230));
        assert_eq!(amt("$ 1,000", AmountStyle::Dot), Ok(100_000));
        assert_eq!(amt("USD 5.00", AmountStyle::Dot), Ok(500));
        assert_eq!(amt("1.234,56", AmountStyle::Comma), Ok(123_456));
        assert_eq!(amt("−7,5", AmountStyle::Comma), Ok(-750));
        assert_eq!(amt("1.234,56", AmountStyle::Auto), Ok(123_456));
        assert_eq!(amt("1,234.56", AmountStyle::Auto), Ok(123_456));
        assert_eq!(amt("12,5", AmountStyle::Auto), Ok(1250));
    }
    #[test]
    fn amount_rejects_instead_of_guessing() {
        assert!(amt("1,234", AmountStyle::Auto).is_err(), "ambiguous");
        assert!(
            amt("12.345", AmountStyle::Dot).is_err(),
            "no silent rounding"
        );
        assert!(amt("", AmountStyle::Dot).is_err());
        assert!(amt("abc", AmountStyle::Dot).is_err());
        assert!(amt("1.2.3", AmountStyle::Dot).is_err());
        assert!(amt("99999999999999999999.00", AmountStyle::Dot).is_err());
    }
    #[test]
    fn zero_decimal_currency() {
        let jpy = Currency::new("JPY").unwrap();
        assert_eq!(
            parse_amount(jpy, "1,500", AmountStyle::Dot)
                .unwrap()
                .minor(),
            1500
        );
        assert!(parse_amount(jpy, "1500.5", AmountStyle::Dot).is_err());
    }
    #[test]
    fn dates() {
        assert_eq!(
            parse_date("2024-01-31", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("20240131120000.000[-5:EST]", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("01/31/2024", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("31/01/2024", DateFormat::Dmy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("31.01.2024", DateFormat::Dmy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("31 Jan 2024", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("Jan 31, 2024", DateFormat::Dmy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("1/ 5'24", DateFormat::Mdy).unwrap(),
            "2024-01-05"
        );
        assert_eq!(
            parse_date("2024-01-31 10:22:33", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
        assert_eq!(
            parse_date("2024-01-31T10:22:33Z", DateFormat::Mdy).unwrap(),
            "2024-01-31"
        );
    }
    #[test]
    fn impossible_dates_rejected() {
        for d in [
            "2024-02-30",
            "13/13/2024",
            "31/04/2024",
            "",
            "hello",
            "2024-01",
            "1/1",
        ] {
            assert!(parse_date(d, DateFormat::Mdy).is_err(), "{d}");
        }
        assert!(parse_date("31/04/2024", DateFormat::Dmy).is_err());
    }
}
