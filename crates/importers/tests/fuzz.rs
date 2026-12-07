#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Robustness: no input, however malformed or hostile, may panic or hang a parser. Errors are fine;
//! panics are not. Random bytes, text-ish noise, and mutated near-valid files are all tried.
use finance_core::Currency;
use importers::*;
use proptest::prelude::*;

fn run_all(bytes: &[u8]) {
    let usd = Currency::new("USD").unwrap();
    let _ = decode_text(bytes);
    let _ = detect_format("x.csv", bytes);
    let _ = detect_format("x.ofx", bytes);
    if let Ok(p) = csv_inspect(bytes, None) {
        let _ = parse_csv(bytes, &p.suggested, usd);
        // an arbitrary, possibly out-of-range mapping must also be safe
        let mut m = p.suggested.clone();
        m.date_col = 999;
        m.amount = AmountCols::Signed { col: 12_345 };
        m.payee_col = Some(77);
        m.memo_cols = vec![5, 99];
        m.id_col = Some(1_000_000);
        let _ = parse_csv(bytes, &m, usd);
    }
    let _ = csv_inspect(bytes, Some(';'));
    let _ = csv_inspect(bytes, Some('\t'));
    for f in [Format::Ofx, Format::Qfx] {
        let _ = parse_ofx(bytes, f);
    }
    for d in [DateFormat::Ymd, DateFormat::Mdy, DateFormat::Dmy] {
        for a in [AmountStyle::Dot, AmountStyle::Comma, AmountStyle::Auto] {
            let _ = parse_qif(bytes, usd, d, a);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..3000)) {
        run_all(&bytes);
    }

    #[test]
    fn text_noise_never_panics(s in "[<>/A-Za-z0-9 .,:;&#\\n\\r\\t^!\\[\\]()'\"=+@-]{0,800}") {
        run_all(s.as_bytes());
    }

    #[test]
    fn amounts_and_dates_never_panic(s in "\\PC{0,60}") {
        let usd = Currency::new("USD").unwrap();
        for st in [AmountStyle::Dot, AmountStyle::Comma, AmountStyle::Auto] {
            let _ = parse_amount(usd, &s, st);
        }
        for f in [DateFormat::Ymd, DateFormat::Mdy, DateFormat::Dmy] {
            let _ = parse_date(&s, f);
        }
    }

    #[test]
    fn mutated_ofx_never_panics(cut in 0usize..600, junk in "[<>/&#;A-Z0-9 .\\n-]{0,30}", at in 0usize..600) {
        let ofx = "OFXHEADER:100\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><ACCTID>123456<ACCTTYPE>CHECKING</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240305<TRNAMT>-4.50<FITID>A1<NAME>COFFEE &amp; CO<MEMO>m</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>10.00<DTASOF>20240331</LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";
        let mut s = ofx.to_string();
        let at = at.min(s.len());
        let at = (0..=at).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
        s.insert_str(at, &junk);
        let cut = cut.min(s.len());
        let cut = (0..=cut).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
        s.truncate(cut);
        run_all(s.as_bytes());
    }

    #[test]
    fn mutated_csv_and_qif_never_panic(rows in proptest::collection::vec(("[0-9/.-]{0,12}", "[A-Za-z \"',]{0,15}", "[0-9.,()$-]{0,12}"), 0..30)) {
        let mut csv = String::from("Date,Description,Amount\n");
        let mut qif = String::from("!Type:Bank\n");
        for (d, p, a) in &rows {
            csv.push_str(&format!("{d},\"{p}\",{a}\n"));
            qif.push_str(&format!("D{d}\nT{a}\nP{p}\n^\n"));
        }
        run_all(csv.as_bytes());
        run_all(qif.as_bytes());
    }
}

#[test]
fn pathological_shapes_are_handled() {
    // very deep nesting, huge numbers of tiny tags, a giant single field, and a lone byte-order mark
    let deep = "<A>".repeat(50_000);
    run_all(deep.as_bytes());
    let many = format!("<OFX>{}</OFX>", "<STMTTRN>".repeat(20_000));
    run_all(many.as_bytes());
    let giant = format!(
        "Date,Description,Amount\n2024-01-01,{},1.00\n",
        "x".repeat(2_000_000)
    );
    run_all(giant.as_bytes());
    run_all(&[0xEF, 0xBB, 0xBF]);
    run_all(&[0xFF, 0xFE]);
    run_all(b"\xff\xfe\x00\x00\xff");
    let amounts = [
        "9".repeat(400),
        format!("{}.{}", "9".repeat(60), "9".repeat(60)),
        "-".repeat(500),
        "()".repeat(200),
    ];
    let usd = Currency::new("USD").unwrap();
    for a in amounts {
        assert!(parse_amount(usd, &a, AmountStyle::Auto).is_err() || !a.is_empty());
    }
}
