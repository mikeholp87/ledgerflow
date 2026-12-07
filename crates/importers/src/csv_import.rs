use crate::amount::{parse_amount, parse_date, AmountStyle, DateFormat};
use crate::text::decode_text;
use crate::{bad, Format, ParsedStatement, ParsedTx, Result, RowError, MAX_ROWS};
use finance_core::{Currency, Money};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AmountCols {
    /// One signed column; positive = money into the account.
    Signed { col: usize },
    /// Separate money-out / money-in columns.
    DebitCredit { debit_col: usize, credit_col: usize },
    /// Unsigned amount plus a column saying which way it went.
    Directed {
        amount_col: usize,
        direction_col: usize,
        debit_values: Vec<String>,
        credit_values: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CsvMapping {
    pub has_header: bool,
    pub delimiter: Option<char>,
    #[serde(default)]
    pub skip_rows: usize,
    pub date_col: usize,
    pub date_format: DateFormat,
    pub amount: AmountCols,
    #[serde(default)]
    pub amount_style: AmountStyle,
    /// Flip the sign (credit-card exports often list charges as positive).
    #[serde(default)]
    pub invert_sign: bool,
    pub payee_col: Option<usize>,
    #[serde(default)]
    pub memo_cols: Vec<usize>,
    pub id_col: Option<usize>,
    pub check_col: Option<usize>,
    pub currency_col: Option<usize>,
    pub category_col: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CsvPreview {
    pub delimiter: char,
    pub headers: Vec<String>,
    pub sample: Vec<Vec<String>>,
    pub total_rows: usize,
    pub suggested: CsvMapping,
}

fn detect_delimiter(text: &str) -> u8 {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(10)
        .collect();
    let mut best = (b',', 0usize);
    for d in [b',', b';', b'\t', b'|'] {
        let counts: Vec<usize> = lines
            .iter()
            .map(|l| l.bytes().filter(|b| *b == d).count())
            .collect();
        let first = counts.first().copied().unwrap_or(0);
        if first == 0 {
            continue;
        }
        let score = counts.iter().filter(|c| **c == first).count() * first;
        if score > best.1 {
            best = (d, score);
        }
    }
    best.0
}

/// Non-empty records with their 1-based line number in the file.
fn read_records(text: &str, delim: u8) -> Result<Vec<(usize, Vec<String>)>> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delim)
        .from_reader(text.as_bytes());
    let mut out = vec![];
    let bytes = text.as_bytes();
    let (mut last_off, mut line) = (0usize, 1usize);
    for rec in rdr.records() {
        let rec = rec.or_else(|e| bad(format!("could not read CSV: {e}")))?;
        if out.len() >= MAX_ROWS + 1 {
            return bad(format!("more than {MAX_ROWS} rows; split the file"));
        }
        // The csv reader skips blank lines without counting them, so derive the
        // real line number from the byte offset (incrementally: linear overall).
        let off = rec
            .position()
            .map_or(last_off, |p| usize::try_from(p.byte()).unwrap_or(last_off));
        // The reported offset can point at blank lines preceding the record.
        let mut off = off.max(last_off);
        while matches!(bytes.get(off), Some(b'\n' | b'\r')) {
            off += 1;
        }
        line += bytes
            .get(last_off..off)
            .map_or(0, |b| b.iter().filter(|c| **c == b'\n').count());
        last_off = off;
        out.push((line, rec.iter().map(|c| c.trim().to_string()).collect()));
    }
    out.retain(|(_, r): &(usize, Vec<String>)| r.iter().any(|c| !c.is_empty()));
    Ok(out)
}

fn guess_date_format(samples: &[&str]) -> DateFormat {
    let mut fmt = DateFormat::Mdy;
    for s in samples {
        let parts: Vec<&str> = s
            .split(|c: char| !c.is_ascii_digit())
            .filter(|x| !x.is_empty())
            .collect();
        if let [a, b, ..] = parts.as_slice() {
            if a.len() == 4 {
                return DateFormat::Ymd;
            }
            if a.parse::<u8>().is_ok_and(|n| n > 12) {
                return DateFormat::Dmy;
            }
            if b.parse::<u8>().is_ok_and(|n| n > 12) {
                fmt = DateFormat::Mdy;
            }
        }
    }
    fmt
}

fn find(headers: &[String], any: &[&str], none: &[&str]) -> Option<usize> {
    headers.iter().position(|h| {
        let l = h.to_lowercase();
        any.iter().any(|k| l.contains(k)) && !none.iter().any(|k| l.contains(k))
    })
}

fn suggest(headers: &[String], has_header: bool, sample: &[Vec<String>]) -> CsvMapping {
    let date_col = find(
        headers,
        &["posted", "transaction date", "booking", "trans date"],
        &[],
    )
    .or_else(|| find(headers, &["date"], &[]))
    .unwrap_or(0);
    let debit = find(
        headers,
        &["debit", "withdraw", "paid out", "money out", "outflow"],
        &[],
    );
    let credit = find(
        headers,
        &["credit", "deposit", "paid in", "money in", "inflow"],
        &["card"],
    );
    let signed = find(headers, &["amount", "value"], &["balance"]).unwrap_or(1);
    let amount = match (debit, credit) {
        (Some(d), Some(c)) if find(headers, &["amount"], &["balance"]).is_none() => {
            AmountCols::DebitCredit {
                debit_col: d,
                credit_col: c,
            }
        }
        _ => AmountCols::Signed { col: signed },
    };
    let samples: Vec<&str> = sample
        .iter()
        .filter_map(|r| r.get(date_col).map(String::as_str))
        .collect();
    CsvMapping {
        has_header,
        delimiter: None,
        skip_rows: 0,
        date_col,
        date_format: guess_date_format(&samples),
        amount,
        amount_style: AmountStyle::Dot,
        invert_sign: false,
        payee_col: find(
            headers,
            &[
                "payee",
                "description",
                "merchant",
                "name",
                "details",
                "narrative",
            ],
            &[],
        ),
        memo_cols: find(headers, &["memo", "note", "reference"], &["number", "id"])
            .into_iter()
            .collect(),
        id_col: find(
            headers,
            &[
                "fitid",
                "transaction id",
                "trans id",
                "txn id",
                "unique id",
                "reference number",
                "id",
            ],
            &["paid"],
        ),
        check_col: find(headers, &["check", "cheque"], &[]),
        currency_col: find(headers, &["currency"], &[]),
        category_col: find(headers, &["category"], &[]),
    }
}

/// Inspect a CSV: delimiter, header guess, a few sample rows and a suggested mapping.
pub fn csv_inspect(bytes: &[u8], delimiter: Option<char>) -> Result<CsvPreview> {
    let text = decode_text(bytes)?;
    let delim = match delimiter {
        Some(c) if c.is_ascii() => c as u8,
        Some(_) => return bad("delimiter must be a single ASCII character"),
        None => detect_delimiter(&text),
    };
    let rows = read_records(&text, delim)?;
    let Some((_, first)) = rows.first() else {
        return bad("the file contains no rows");
    };
    let usd = Currency::new("USD").or_else(|e| bad(e.to_string()))?;
    let looks_data = first.iter().any(|c| {
        parse_date(c, DateFormat::Mdy).is_ok()
            || (c.chars().any(|ch| ch.is_ascii_digit())
                && parse_amount(usd, c, AmountStyle::Auto).is_ok())
    });
    let has_header = !looks_data;
    let headers: Vec<String> = if has_header {
        first.clone()
    } else {
        (1..=first.len()).map(|i| format!("Column {i}")).collect()
    };
    let body: Vec<Vec<String>> = rows
        .iter()
        .skip(usize::from(has_header))
        .map(|(_, r)| r.clone())
        .collect();
    let sample: Vec<Vec<String>> = body.iter().take(8).cloned().collect();
    let mut suggested = suggest(&headers, has_header, &sample);
    suggested.delimiter = Some(char::from(delim));
    Ok(CsvPreview {
        delimiter: char::from(delim),
        headers,
        sample,
        total_rows: body.len(),
        suggested,
    })
}

fn cell(row: &[String], i: usize) -> &str {
    row.get(i).map_or("", String::as_str)
}

/// Parse CSV with an explicit mapping. `default_currency` is used for rows with
/// no currency column value. Rows that fail are listed in `errors` and skipped.
pub fn parse_csv(
    bytes: &[u8],
    m: &CsvMapping,
    default_currency: Currency,
) -> Result<ParsedStatement> {
    let text = decode_text(bytes)?;
    let delim = match m.delimiter {
        Some(c) if c.is_ascii() => c as u8,
        Some(_) => return bad("delimiter must be a single ASCII character"),
        None => detect_delimiter(&text),
    };
    let rows = read_records(&text, delim)?;
    let skip = m.skip_rows + usize::from(m.has_header);
    let mut st = ParsedStatement::new(Format::Csv);
    for (row_no, row) in rows.iter().skip(skip) {
        let row_no = *row_no;
        match one_row(row, row_no, m, default_currency) {
            Ok(Some(t)) => st.transactions.push(t),
            Ok(None) => {}
            Err(message) => st.errors.push(RowError { row_no, message }),
        }
    }
    if st.transactions.is_empty() && st.errors.is_empty() {
        st.warnings.push("no transactions found".into());
    }
    Ok(st)
}

fn one_row(
    row: &[String],
    row_no: usize,
    m: &CsvMapping,
    default_cur: Currency,
) -> std::result::Result<Option<ParsedTx>, String> {
    let cur = match m
        .currency_col
        .map(|c| cell(row, c))
        .filter(|c| !c.is_empty())
    {
        Some(code) => Currency::new(&code.to_ascii_uppercase())
            .map_err(|_| format!("unsupported currency {code:?}"))?,
        None => default_cur,
    };
    let date = parse_date(cell(row, m.date_col), m.date_format)?;
    let amt = |i: usize| parse_amount(cur, cell(row, i), m.amount_style);
    let neg = |x: Money| x.checked_neg().map_err(|e| e.to_string());
    let abs = |x: Money| if x.minor() < 0 { neg(x) } else { Ok(x) };
    let mut amount = match &m.amount {
        AmountCols::Signed { col } => amt(*col)?,
        AmountCols::DebitCredit {
            debit_col,
            credit_col,
        } => {
            let (d, c) = (cell(row, *debit_col), cell(row, *credit_col));
            match (d.is_empty(), c.is_empty()) {
                (true, true) => return Err("no debit or credit amount".into()),
                (false, false) => {
                    let (dm, cm) = (abs(amt(*debit_col)?)?, abs(amt(*credit_col)?)?);
                    if dm.is_zero() {
                        cm
                    } else if cm.is_zero() {
                        neg(dm)?
                    } else {
                        return Err("both debit and credit are filled in".into());
                    }
                }
                (false, true) => neg(abs(amt(*debit_col)?)?)?,
                (true, false) => abs(amt(*credit_col)?)?,
            }
        }
        AmountCols::Directed {
            amount_col,
            direction_col,
            debit_values,
            credit_values,
        } => {
            let dir = cell(row, *direction_col).to_lowercase();
            let hit = |v: &[String]| v.iter().any(|x| x.to_lowercase() == dir);
            let a = abs(amt(*amount_col)?)?;
            if hit(debit_values) {
                neg(a)?
            } else if hit(credit_values) {
                a
            } else {
                return Err(format!("unrecognised direction {dir:?}"));
            }
        }
    };
    if m.invert_sign {
        amount = neg(amount)?;
    }
    if amount.is_zero() {
        return Err("amount is zero".into());
    }
    let opt = |c: Option<usize>| c.map(|i| cell(row, i).to_string()).unwrap_or_default();
    let memo = m
        .memo_cols
        .iter()
        .map(|i| cell(row, *i))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" — ");
    let id = opt(m.id_col);
    let cat = opt(m.category_col);
    Ok(Some(ParsedTx {
        row_no,
        date,
        amount,
        payee: opt(m.payee_col),
        memo,
        external_id: (!id.is_empty()).then_some(id),
        check_number: opt(m.check_col),
        category_hint: (!cat.is_empty()).then_some(cat),
        transfer_hint: None,
        splits: vec![],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn usd() -> Currency {
        Currency::new("USD").unwrap()
    }
    const SIMPLE: &str = "Date,Description,Amount,Reference\n2024-03-01,COFFEE SHOP,-4.50,A1\n2024-03-02,PAYCHECK,\"2,500.00\",A2\n\n2024-03-03,BAD,abc,A3\n";

    #[test]
    fn inspect_suggests_a_working_mapping() {
        let p = csv_inspect(SIMPLE.as_bytes(), None).unwrap();
        assert_eq!(p.delimiter, ',');
        assert!(p.suggested.has_header);
        assert_eq!(p.total_rows, 3);
        assert_eq!(p.suggested.date_col, 0);
        assert_eq!(p.suggested.payee_col, Some(1));
        assert_eq!(p.suggested.amount, AmountCols::Signed { col: 2 });
        assert_eq!(p.suggested.date_format, DateFormat::Ymd);
        let s = parse_csv(SIMPLE.as_bytes(), &p.suggested, usd()).unwrap();
        assert_eq!(s.transactions.len(), 2);
        assert_eq!(s.transactions[0].amount.minor(), -450);
        assert_eq!(s.transactions[1].amount.minor(), 250_000);
        assert_eq!(s.errors.len(), 1, "bad row reported, not guessed");
        assert_eq!(s.errors[0].row_no, 5);
    }

    #[test]
    fn debit_credit_columns_and_semicolons() {
        let csv = "Datum;Beschreibung;Soll;Haben\n31.01.2024;Miete;800,00;\n01.02.2024;Gehalt;;2.000,00\n";
        let p = csv_inspect(csv.as_bytes(), None).unwrap();
        assert_eq!(p.delimiter, ';');
        let mut m = p.suggested.clone();
        m.date_format = DateFormat::Dmy;
        m.amount_style = AmountStyle::Comma;
        m.amount = AmountCols::DebitCredit {
            debit_col: 2,
            credit_col: 3,
        };
        let s = parse_csv(csv.as_bytes(), &m, Currency::new("EUR").unwrap()).unwrap();
        assert_eq!(s.transactions.len(), 2, "{:?}", s.errors);
        assert_eq!(s.transactions[0].amount.minor(), -80_000);
        assert_eq!(s.transactions[1].amount.minor(), 200_000);
        assert_eq!(s.transactions[1].date, "2024-02-01");
    }

    #[test]
    fn directed_amounts_invert_and_ids() {
        let csv = "Date,Payee,Amt,Type,TxnID,Cur\n03/05/2024,Shop,10.00,DR,x1,USD\n03/06/2024,Refund,3.00,CR,x2,\n03/07/2024,Odd,3.00,??,x3,\n03/08/2024,Euro shop,5.00,DR,x4,EUR\n";
        let m = CsvMapping {
            has_header: true,
            delimiter: None,
            skip_rows: 0,
            date_col: 0,
            date_format: DateFormat::Mdy,
            amount: AmountCols::Directed {
                amount_col: 2,
                direction_col: 3,
                debit_values: vec!["DR".into()],
                credit_values: vec!["CR".into()],
            },
            amount_style: AmountStyle::Dot,
            invert_sign: false,
            payee_col: Some(1),
            memo_cols: vec![],
            id_col: Some(4),
            check_col: None,
            currency_col: Some(5),
            category_col: None,
        };
        let s = parse_csv(csv.as_bytes(), &m, usd()).unwrap();
        assert_eq!(s.transactions.len(), 3);
        assert_eq!(s.transactions[0].amount.minor(), -1000);
        assert_eq!(s.transactions[1].amount.minor(), 300);
        assert_eq!(s.transactions[2].amount.currency().code(), "EUR");
        assert_eq!(s.transactions[0].external_id.as_deref(), Some("x1"));
        assert_eq!(s.errors.len(), 1);
        let mut inv = m.clone();
        inv.invert_sign = true;
        let s2 = parse_csv(csv.as_bytes(), &inv, usd()).unwrap();
        assert_eq!(s2.transactions[0].amount.minor(), 1000);
    }

    #[test]
    fn headerless_file_is_detected() {
        let csv = "2024-03-01,Coffee,-4.50\n2024-03-02,Pay,100.00\n";
        let p = csv_inspect(csv.as_bytes(), None).unwrap();
        assert!(!p.suggested.has_header);
        assert_eq!(p.total_rows, 2);
    }

    #[test]
    fn quoted_fields_with_delimiters_and_newlines() {
        let csv = "Date,Description,Amount\n2024-03-01,\"Shop, Inc.\nline2\",-1.00\n";
        let p = csv_inspect(csv.as_bytes(), None).unwrap();
        let s = parse_csv(csv.as_bytes(), &p.suggested, usd()).unwrap();
        assert_eq!(s.transactions[0].payee, "Shop, Inc.\nline2");
    }

    #[test]
    fn rejects_binary_and_empty() {
        assert!(csv_inspect(b"", None).is_err());
        assert!(csv_inspect(b"PK\x03\x04\0\0", None).is_err());
    }
}
