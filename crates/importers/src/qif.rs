use crate::amount::{parse_amount, parse_date, AmountStyle, DateFormat};
use crate::text::decode_text;
use crate::{bad, Format, ParsedSplit, ParsedStatement, ParsedTx, Result, RowError, MAX_ROWS};
use finance_core::{Currency, Money};

#[derive(Default)]
struct Rec {
    date: String,
    amount: String,
    payee: String,
    memo: String,
    number: String,
    category: String,
    splits: Vec<(String, String, String)>,
    start_line: usize,
}

/// Parse a QIF bank/cash/credit-card register. Investment registers are rejected.
pub fn parse_qif(
    bytes: &[u8],
    currency: Currency,
    fmt: DateFormat,
    style: AmountStyle,
) -> Result<ParsedStatement> {
    let text = decode_text(bytes)?;
    let mut st = ParsedStatement::new(Format::Qif);
    st.currency = None;
    let mut in_data = false;
    let mut rec = Rec::default();
    let mut has_fields = false;
    let mut n = 0usize;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if let Some(h) = line.strip_prefix('!') {
            let h = h.to_ascii_lowercase();
            if let Some(kind) = h.strip_prefix("type:") {
                let kind = kind.trim();
                if kind.starts_with("invst")
                    || kind.starts_with("prices")
                    || kind.starts_with("security")
                {
                    return bad("investment QIF registers are not supported yet");
                }
                in_data = ["bank", "cash", "ccard", "oth a", "oth l"]
                    .iter()
                    .any(|k| kind.starts_with(k));
                if !in_data {
                    st.warnings.push(format!("skipped QIF section {kind:?}"));
                }
            } else {
                in_data = false; // !Account, !Option:, !Clear: ...
            }
            continue;
        }
        if !in_data {
            continue;
        }
        let Some(tag) = line.chars().next() else {
            continue;
        };
        let val = line.get(tag.len_utf8()..).unwrap_or("").trim();
        if tag == '^' {
            if has_fields {
                n += 1;
                if n > MAX_ROWS {
                    return bad(format!("more than {MAX_ROWS} records; split the file"));
                }
                finish(std::mem::take(&mut rec), n, currency, fmt, style, &mut st);
            }
            has_fields = false;
            continue;
        }
        if !has_fields {
            rec.start_line = i + 1;
        }
        has_fields = true;
        match tag {
            'D' => rec.date = val.into(),
            'T' => rec.amount = val.into(),
            'P' => rec.payee = val.into(),
            'M' => rec.memo = val.into(),
            'N' => rec.number = val.into(),
            'L' => rec.category = val.into(),
            'S' => rec.splits.push((val.into(), String::new(), String::new())),
            'E' => {
                if let Some(s) = rec.splits.last_mut() {
                    s.1 = val.into();
                }
            }
            '$' => {
                if let Some(s) = rec.splits.last_mut() {
                    s.2 = val.into();
                }
            }
            _ => {} // C (cleared flag), A (address), U, etc.
        }
    }
    if has_fields {
        n += 1;
        st.warnings
            .push("last QIF record had no ^ terminator; read anyway".into());
        finish(rec, n, currency, fmt, style, &mut st);
    }
    if st.transactions.is_empty() && st.errors.is_empty() {
        return bad("no QIF bank, cash or credit-card transactions found");
    }
    Ok(st)
}

fn finish(
    r: Rec,
    n: usize,
    cur: Currency,
    fmt: DateFormat,
    style: AmountStyle,
    st: &mut ParsedStatement,
) {
    let mut err = |m: String| {
        st.errors.push(RowError {
            row_no: n,
            message: format!("line {}: {m}", r.start_line),
        })
    };
    let date = match parse_date(&r.date, fmt) {
        Ok(d) => d,
        Err(e) => return err(e),
    };
    let amount = match parse_amount(cur, &r.amount, style) {
        Ok(a) if a.is_zero() => return err("amount is zero".into()),
        Ok(a) => a,
        Err(e) => return err(e),
    };
    let (mut category_hint, mut transfer_hint) = (None, None);
    let cat = r.category.trim();
    if let Some(inner) = cat.strip_prefix('[') {
        let name = inner.split(']').next().unwrap_or("").trim();
        if !name.is_empty() {
            transfer_hint = Some(name.to_string());
        }
    } else if !cat.is_empty() {
        category_hint = Some(cat.split('/').next().unwrap_or(cat).trim().to_string());
    }
    let mut splits = vec![];
    let mut warn = None;
    if !r.splits.is_empty() {
        let mut total = Money::zero(cur);
        let mut ok = true;
        for (c, memo, a) in &r.splits {
            match parse_amount(cur, a, style).and_then(|m| {
                total
                    .checked_add(m)
                    .map(|t| (m, t))
                    .map_err(|e| e.to_string())
            }) {
                Ok((m, t)) => {
                    total = t;
                    splits.push(ParsedSplit {
                        category_hint: c.split('/').next().unwrap_or(c).trim().to_string(),
                        memo: memo.clone(),
                        amount: m,
                    });
                }
                Err(_) => ok = false,
            }
        }
        if !ok || total != amount {
            splits.clear();
            warn = Some(format!(
                "record {n}: split amounts do not add up to the total; imported without splits"
            ));
        }
    }
    if let Some(w) = warn {
        st.warnings.push(w);
    }
    st.transactions.push(ParsedTx {
        row_no: n,
        date,
        amount,
        payee: r.payee,
        memo: r.memo,
        external_id: None, // QIF has no stable transaction id
        check_number: r.number,
        category_hint,
        transfer_hint,
        splits,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Result<ParsedStatement> {
        parse_qif(
            s.as_bytes(),
            Currency::new("USD").unwrap(),
            DateFormat::Mdy,
            AmountStyle::Dot,
        )
    }
    #[test]
    fn bank_register_with_transfer_category_and_split() {
        let q = "!Type:Bank\nD3/ 5'24\nT-45.00\nPCoffee Co\nMLatte\nN101\nLFood:Coffee\n^\nD03/06/2024\nT1,000.00\nPPay\nL[Savings]\n^\nD03/07/2024\nT-30.00\nPStore\nSGroceries\nE food\n$-20.00\nSHome\n$-10.00\n^\n";
        let s = p(q).unwrap();
        assert_eq!(s.transactions.len(), 3, "{:?}", s.errors);
        let t = &s.transactions[0];
        assert_eq!(
            (t.date.as_str(), t.amount.minor(), t.payee.as_str()),
            ("2024-03-05", -4500, "Coffee Co")
        );
        assert_eq!(t.check_number, "101");
        assert_eq!(t.category_hint.as_deref(), Some("Food:Coffee"));
        assert_eq!(s.transactions[1].transfer_hint.as_deref(), Some("Savings"));
        assert_eq!(s.transactions[1].amount.minor(), 100_000);
        assert_eq!(s.transactions[2].splits.len(), 2);
        assert!(s.transactions.iter().all(|t| t.external_id.is_none()));
    }
    #[test]
    fn bad_split_sum_falls_back_and_warns() {
        let s = p("!Type:CCard\nD1/1/2024\nT-30.00\nSA\n$-20.00\n^\n").unwrap();
        assert!(s.transactions[0].splits.is_empty());
        assert_eq!(s.warnings.len(), 1);
    }
    #[test]
    fn rejects_investment_and_reports_bad_rows() {
        assert!(p("!Type:Invst\nD1/1/2024\n^\n").is_err());
        let s = p("!Type:Bank\nDnot a date\nT1.00\n^\nD1/2/2024\nT2.00\n^\n").unwrap();
        assert_eq!(s.transactions.len(), 1);
        assert_eq!(s.errors.len(), 1);
        assert!(p("hello").is_err());
    }
}
