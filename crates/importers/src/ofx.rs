//! OFX / QFX reader for both SGML (v1.x) and XML (v2.x) flavours. A small
//! tag tokenizer only: no DTD, no entity expansion beyond the five XML
//! entities and numeric references, so there is no XXE / entity-bomb surface.

use crate::amount::{parse_amount, parse_date, AmountStyle, DateFormat};
use crate::text::decode_text;
use crate::{bad, mask, Format, ParsedStatement, ParsedTx, Result, RowError, MAX_ROWS};
use finance_core::{Currency, Money};
use std::collections::HashMap;

/// Aggregates (elements that contain other elements). Only these are tracked
/// on the stack, because SGML leaves have no closing tag.
const AGGREGATES: &[&str] = &[
    "OFX",
    "SIGNONMSGSRSV1",
    "SONRS",
    "BANKMSGSRSV1",
    "STMTTRNRS",
    "STMTRS",
    "BANKACCTFROM",
    "BANKTRANLIST",
    "STMTTRN",
    "LEDGERBAL",
    "AVAILBAL",
    "CREDITCARDMSGSRSV1",
    "CCSTMTTRNRS",
    "CCSTMTRS",
    "CCACCTFROM",
    "INVSTMTMSGSRSV1",
    "INVSTMTTRNRS",
    "INVSTMTRS",
    "PAYEE",
    "CURRENCY",
    "ORIGCURRENCY",
    "STATUS",
    "SECLISTMSGSRSV1",
];

enum Ev {
    Open(String, String),
    Close(String),
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.trim().to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.trim();
    while let Some(i) = rest.find('&') {
        out.push_str(rest.get(..i).unwrap_or(""));
        rest = rest.get(i..).unwrap_or("");
        let end = rest.find(';').filter(|e| *e <= 8);
        let rep = end.and_then(|e| match rest.get(1..e)? {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => {
                let code = n.strip_prefix('#')?;
                let v = match code.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok()?,
                    None => code.parse().ok()?,
                };
                char::from_u32(v)
            }
        });
        match (rep, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = rest.get(e + 1..).unwrap_or("");
            }
            _ => {
                out.push('&'); // bare ampersand in legacy SGML ("AT&T")
                rest = rest.get(1..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    out
}

fn tokenize(body: &str) -> Vec<Ev> {
    let mut evs = vec![];
    let mut rest = body;
    while let Some(i) = rest.find('<') {
        rest = rest.get(i + 1..).unwrap_or("");
        let Some(j) = rest.find('>') else { break };
        let tag = rest.get(..j).unwrap_or("").trim();
        rest = rest.get(j + 1..).unwrap_or("");
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            evs.push(Ev::Close(name.trim().to_ascii_uppercase()));
            continue;
        }
        let name = tag.trim_end_matches('/').trim().to_ascii_uppercase();
        let text_end = rest.find('<').unwrap_or(rest.len());
        evs.push(Ev::Open(name, unescape(rest.get(..text_end).unwrap_or(""))));
    }
    evs
}

#[derive(Default)]
struct Tx(HashMap<&'static str, String>);
impl Tx {
    fn get(&self, k: &str) -> &str {
        self.0.get(k).map_or("", String::as_str)
    }
}

/// A statement being read, with the pieces that need the currency to finish.
struct Cur {
    st: ParsedStatement,
    cur: Option<String>,
    bal_raw: Option<String>,
}

fn aggregate(name: &str) -> Option<&'static str> {
    AGGREGATES.iter().find(|a| **a == name).copied()
}

/// Parse every bank / credit-card statement in an OFX or QFX file.
pub fn parse_ofx(bytes: &[u8], format: Format) -> Result<Vec<ParsedStatement>> {
    let text = decode_text(bytes)?;
    let Some(start) = text.to_ascii_uppercase().find("<OFX") else {
        return bad("not an OFX file: no <OFX> element found");
    };
    let evs = tokenize(text.get(start..).unwrap_or(""));
    let mut out: Vec<ParsedStatement> = vec![];
    let mut stack: Vec<&'static str> = vec![];
    let mut file_cur: Option<String> = None;
    let mut cur: Option<Cur> = None;
    let mut tx: Option<Tx> = None;
    let (mut skipping_inv, mut n, mut inv_warned) = (false, 0usize, false);

    for ev in evs {
        match ev {
            Ev::Open(name, val) => {
                if let (Some(a), true) = (aggregate(&name), val.is_empty()) {
                    stack.push(a);
                    match a {
                        "INVSTMTRS" => skipping_inv = true,
                        "STMTRS" | "CCSTMTRS" => {
                            cur = Some(Cur {
                                st: ParsedStatement::new(format),
                                cur: None,
                                bal_raw: None,
                            });
                        }
                        "STMTTRN" if !skipping_inv => tx = Some(Tx::default()),
                        _ => {}
                    }
                    continue;
                }
                if skipping_inv || val.is_empty() {
                    continue;
                }
                let inside = |a: &str| stack.contains(&a);
                if let Some(t) = tx.as_mut() {
                    let key: Option<&'static str> = match name.as_str() {
                        "TRNTYPE" => Some("TRNTYPE"),
                        "DTPOSTED" => Some("DTPOSTED"),
                        "DTUSER" => Some("DTUSER"),
                        "TRNAMT" => Some("TRNAMT"),
                        "FITID" => Some("FITID"),
                        "CHECKNUM" => Some("CHECKNUM"),
                        "REFNUM" => Some("REFNUM"),
                        "NAME" => Some("NAME"),
                        "MEMO" => Some("MEMO"),
                        "CURSYM" if inside("ORIGCURRENCY") => Some("ORIG_SYM"),
                        "CURRATE" if inside("ORIGCURRENCY") => Some("ORIG_RATE"),
                        _ => None,
                    };
                    if let Some(k) = key {
                        t.0.entry(k).or_insert(val);
                    }
                } else if name == "CURDEF" {
                    match cur.as_mut() {
                        Some(c) => c.cur = Some(val.to_ascii_uppercase()),
                        None => file_cur = Some(val.to_ascii_uppercase()),
                    }
                } else if let Some(c) = cur.as_mut() {
                    match name.as_str() {
                        "ACCTID" => c.st.account_ref = mask(&val),
                        "BANKID" => c.st.bank_id = val,
                        "ACCTTYPE" => c.st.account_type = val,
                        "BALAMT" if inside("LEDGERBAL") => c.bal_raw = Some(val),
                        "DTASOF" if inside("LEDGERBAL") => {
                            c.st.balance_date = parse_date(&val, DateFormat::Ymd).ok();
                        }
                        _ => {}
                    }
                }
            }
            Ev::Close(name) => {
                if stack.last().is_some_and(|t| *t == name) {
                    stack.pop();
                }
                match name.as_str() {
                    "STMTTRN" => {
                        if let (Some(t), Some(c)) = (tx.take(), cur.as_mut()) {
                            n += 1;
                            if n > MAX_ROWS {
                                return bad(format!(
                                    "more than {MAX_ROWS} transactions; split the file"
                                ));
                            }
                            let code = c.cur.clone().or_else(|| file_cur.clone());
                            finish_tx(&t, n, code.as_deref(), &mut c.st);
                        }
                    }
                    "STMTRS" | "CCSTMTRS" => {
                        if let Some(c) = cur.take() {
                            out.push(finalize(c, file_cur.as_deref()));
                        }
                    }
                    "INVSTMTRS" => {
                        skipping_inv = false;
                        inv_warned = true;
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(mut c) = cur.take() {
        c.st.warnings
            .push("statement was not closed properly; read what was there".into());
        out.push(finalize(c, file_cur.as_deref()));
    }
    if out.is_empty() {
        return bad("no bank or credit-card statements found in this file");
    }
    if inv_warned {
        for s in &mut out {
            s.warnings
                .push("investment statements in this file were skipped (not supported yet)".into());
        }
    }
    Ok(out)
}

fn finalize(c: Cur, file_cur: Option<&str>) -> ParsedStatement {
    let Cur {
        mut st,
        cur,
        bal_raw,
    } = c;
    if let Some(code) = cur.or_else(|| file_cur.map(str::to_string)) {
        match Currency::new(&code) {
            Ok(cu) => {
                st.currency = Some(cu);
                st.ledger_balance =
                    bal_raw.and_then(|b| parse_amount(cu, &b, AmountStyle::Auto).ok());
            }
            Err(_) => st
                .warnings
                .push(format!("unsupported statement currency {code:?}")),
        }
    } else {
        st.warnings
            .push("statement does not state a currency".into());
    }
    st
}

fn finish_tx(t: &Tx, n: usize, cur_code: Option<&str>, st: &mut ParsedStatement) {
    let mut err = |m: &str| {
        st.errors.push(RowError {
            row_no: n,
            message: m.to_string(),
        });
    };
    let Some(code) = cur_code else {
        return err("statement has no CURDEF currency");
    };
    let Ok(cur) = Currency::new(code) else {
        return err(&format!("unsupported currency {code:?}"));
    };
    let date_raw = if t.get("DTPOSTED").is_empty() {
        t.get("DTUSER")
    } else {
        t.get("DTPOSTED")
    };
    let date = match parse_date(date_raw, DateFormat::Ymd) {
        Ok(d) => d,
        Err(e) => return err(&e),
    };
    let amount: Money = match parse_amount(cur, t.get("TRNAMT"), AmountStyle::Auto) {
        Ok(a) if a.is_zero() => return err("amount is zero"),
        Ok(a) => a,
        Err(e) => return err(&e),
    };
    let (name, memo) = (t.get("NAME"), t.get("MEMO"));
    let mut memo_out = if name.is_empty() {
        String::new()
    } else {
        memo.to_string()
    };
    if !t.get("ORIG_SYM").is_empty() {
        let rate = t.get("ORIG_RATE");
        let note = format!(
            "[original currency {}{}]",
            t.get("ORIG_SYM"),
            if rate.is_empty() {
                String::new()
            } else {
                format!(", rate {rate}")
            }
        );
        memo_out = format!("{memo_out} {note}").trim().to_string();
    }
    let fitid = t.get("FITID");
    let check = if t.get("CHECKNUM").is_empty() {
        t.get("REFNUM")
    } else {
        t.get("CHECKNUM")
    };
    st.transactions.push(ParsedTx {
        row_no: n,
        date,
        amount,
        payee: if name.is_empty() {
            memo.to_string()
        } else {
            name.to_string()
        },
        memo: memo_out,
        external_id: (!fitid.is_empty() && fitid.chars().count() <= 255).then(|| fitid.to_string()),
        check_number: check.to_string(),
        category_hint: None,
        transfer_hint: None,
        splits: vec![],
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SGML: &str = "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\nSECURITY:NONE\nENCODING:USASCII\nCHARSET:1252\nCOMPRESSION:NONE\nOLDFILEUID:NONE\nNEWFILEUID:NONE\n\n<OFX>\n<SIGNONMSGSRSV1><SONRS><STATUS><CODE>0<SEVERITY>INFO</STATUS><DTSERVER>20240305<LANGUAGE>ENG</SONRS></SIGNONMSGSRSV1>\n<BANKMSGSRSV1><STMTTRNRS><TRNUID>1<STATUS><CODE>0<SEVERITY>INFO</STATUS>\n<STMTRS><CURDEF>USD\n<BANKACCTFROM><BANKID>123456789<ACCTID>000111222333<ACCTTYPE>CHECKING</BANKACCTFROM>\n<BANKTRANLIST><DTSTART>20240301<DTEND>20240331\n<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240305120000[-5:EST]<TRNAMT>-4.50<FITID>T-0001<NAME>COFFEE &amp; CO<MEMO>card 1234</STMTTRN>\n<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240305<TRNAMT>-4.50<FITID>T-0002<NAME>COFFEE & CO<MEMO>card 1234</STMTTRN>\n<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20240306<TRNAMT>1,250.00<FITID>T-0003<NAME>PAYROLL<CHECKNUM>77</STMTTRN>\n<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240307<TRNAMT>-1.234<FITID>T-0004<NAME>TOO PRECISE</STMTTRN>\n</BANKTRANLIST>\n<LEDGERBAL><BALAMT>1000.25<DTASOF>20240331</LEDGERBAL>\n<AVAILBAL><BALAMT>999.00<DTASOF>20240331</AVAILBAL>\n</STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n";

    #[test]
    fn sgml_statement() {
        let v = parse_ofx(SGML.as_bytes(), Format::Ofx).unwrap();
        assert_eq!(v.len(), 1);
        let s = &v[0];
        assert_eq!(s.currency.unwrap().code(), "USD");
        assert_eq!(
            s.account_ref, "••••2333",
            "only the last 4 characters are kept"
        );
        assert_eq!(s.bank_id, "123456789");
        assert_eq!(s.transactions.len(), 3, "{:?}", s.errors);
        assert_eq!(
            s.errors.len(),
            1,
            "over-precise amount is rejected, not rounded"
        );
        let t = &s.transactions[0];
        assert_eq!(t.date, "2024-03-05");
        assert_eq!(t.amount.minor(), -450);
        assert_eq!(t.payee, "COFFEE & CO");
        assert_eq!(t.memo, "card 1234");
        assert_eq!(t.external_id.as_deref(), Some("T-0001"));
        assert_eq!(s.transactions[1].payee, "COFFEE & CO", "bare & kept");
        assert_eq!(s.transactions[2].amount.minor(), 125_000);
        assert_eq!(s.transactions[2].check_number, "77");
        assert_eq!(
            s.ledger_balance.unwrap().minor(),
            100_025,
            "LEDGERBAL, not AVAILBAL"
        );
        assert_eq!(s.balance_date.as_deref(), Some("2024-03-31"));
    }

    const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<?OFX OFXHEADER=\"200\" VERSION=\"211\"?>\n<OFX><CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>EUR</CURDEF><CCACCTFROM><ACCTID>4111111111111111</ACCTID></CCACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT</TRNTYPE><DTPOSTED>20240310</DTPOSTED><TRNAMT>-20.00</TRNAMT><FITID>E1</FITID><PAYEE><NAME>Bäckerei</NAME></PAYEE><ORIGCURRENCY><CURRATE>0.92</CURRATE><CURSYM>USD</CURSYM></ORIGCURRENCY></STMTTRN></BANKTRANLIST></CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>";

    #[test]
    fn xml_credit_card_with_original_currency() {
        let v = parse_ofx(XML.as_bytes(), Format::Qfx).unwrap();
        let t = &v[0].transactions[0];
        assert_eq!(v[0].currency.unwrap().code(), "EUR");
        assert_eq!(t.payee, "Bäckerei");
        assert_eq!(t.amount.minor(), -2000);
        assert!(t.memo.contains("original currency USD"));
        assert_eq!(v[0].account_ref, "••••1111");
    }

    #[test]
    fn multiple_statements_and_investment_skip() {
        let two = format!(
            "{}{}",
            SGML.trim_end().trim_end_matches("</OFX>").trim_end(),
            "<INVSTMTMSGSRSV1><INVSTMTTRNRS><INVSTMTRS><CURDEF>USD<INVTRANLIST><STMTTRN><DTPOSTED>20240101<TRNAMT>5.00<FITID>X</STMTTRN></INVTRANLIST></INVSTMTRS></INVSTMTTRNRS></INVSTMTMSGSRSV1></OFX>"
        );
        let v = parse_ofx(two.as_bytes(), Format::Ofx).unwrap();
        assert_eq!(v.len(), 1, "investment statement is skipped, not mixed in");
        assert_eq!(v[0].transactions.len(), 3);
        assert!(v[0].warnings.iter().any(|w| w.contains("investment")));
    }

    #[test]
    fn hostile_input_does_not_expand_entities() {
        let evil = SGML.replace("COFFEE &amp; CO", "&lol9;&#x41;&#9999999999;");
        let v = parse_ofx(evil.as_bytes(), Format::Ofx).unwrap();
        assert_eq!(v[0].transactions[0].payee, "&lol9;A&#9999999999;");
        assert!(parse_ofx(b"<html>nope</html>", Format::Ofx).is_err());
    }
}
