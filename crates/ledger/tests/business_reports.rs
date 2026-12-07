#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 5b: business P&L, aging, sales tax, tax organisation, overview and accountant export.
mod common;
use common::*;
use finance_core::Money;
use ledger::accountant;
use ledger::business::*;
use ledger::business_reports::*;
use ledger::invoicing::*;
use ledger::*;

fn client(t: &mut T, name: &str, terms: Option<i64>) -> i64 {
    create_client(
        t.conn(),
        &ClientInput {
            name: name.into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: terms,
            notes: String::new(),
        },
    )
    .unwrap()
}

fn invoice(
    t: &mut T,
    c: i64,
    date: &str,
    qty: &str,
    price: i64,
    rate: Option<&str>,
    cat: i64,
) -> i64 {
    let id = create_draft(
        t.conn(),
        &DraftInput {
            client_id: c,
            currency: cur("USD"),
            issue_date: date.into(),
            due_date: None,
            notes: String::new(),
            lines: vec![LineInput {
                description: "Work".into(),
                quantity: qty.into(),
                unit_price: usd(price),
                tax_rate: rate.map(Into::into),
                tax_name: rate.map(|_| "VAT".into()),
                category_id: Some(cat),
            }],
        },
    )
    .unwrap();
    issue(t.conn(), id, date).unwrap();
    id
}

fn biz(date: &str) -> Meta {
    Meta {
        date: date.into(),
        classification: Classification::Business,
        ..Default::default()
    }
}

/// A worked quarter. Returns (checking, consulting, acme).
fn quarter(t: &mut T) -> (i64, i64, i64) {
    let chk = t.checking("Checking", 1_000_000);
    let consulting = t.category("Consulting");
    let acme = client(t, "Acme", Some(30));
    invoice(t, acme, "2026-01-15", "10", 15_000, Some("7"), consulting); // net 150,000 + tax 10,500
    invoice(t, acme, "2026-02-10", "1", 40_000, None, consulting);
    let c = invoice(t, acme, "2026-03-01", "1", 20_000, None, consulting);
    void_invoice(t.conn(), c, "duplicate", "2026-03-05").unwrap(); // must net out
    let sw = t.category("Software subscriptions");
    let office = t.category("Business expenses");
    let travel = t.category("Travel");
    let food = t.category("Food and groceries");
    tx::record_expense(t.conn(), &single(biz("2026-01-20"), chk, sw, usd(5_000))).unwrap();
    tx::record_expense(
        t.conn(),
        &single(biz("2026-02-05"), chk, office, usd(12_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(biz("2026-03-02"), chk, travel, usd(30_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-02-14"), chk, food, usd(99_999)),
    )
    .unwrap(); // personal
    (chk, consulting, acme)
}

#[test]
fn profit_and_loss_matches_hand_arithmetic_and_voided_invoices_net_out() {
    let mut t = setup();
    quarter(&mut t);
    let p = profit_and_loss(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    assert_eq!(p.months, vec!["2026-01", "2026-02", "2026-03"]);
    assert_eq!(
        p.income_by_month
            .iter()
            .map(|m| m.minor())
            .collect::<Vec<_>>(),
        vec![150_000, 40_000, 0],
        "March: issued then voided = nothing"
    );
    assert_eq!(
        p.income_total.minor(),
        190_000,
        "income excludes the sales tax"
    );
    assert_eq!(
        p.expenses_by_month
            .iter()
            .map(|m| m.minor())
            .collect::<Vec<_>>(),
        vec![5_000, 12_000, 30_000]
    );
    assert_eq!(
        p.expenses_total.minor(),
        47_000,
        "the personal grocery spend is not a business expense"
    );
    assert_eq!(p.net_total.minor(), 143_000);
    assert_eq!(
        p.net_by_month.iter().map(|m| m.minor()).collect::<Vec<_>>(),
        vec![145_000, 28_000, -30_000]
    );
    assert_eq!(p.income.len(), 1);
    assert_eq!(
        (p.income[0].name.as_str(), p.income[0].total.minor()),
        ("Consulting", 190_000)
    );
    assert_eq!(
        p.expenses
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Travel", "Business expenses", "Software subscriptions"],
        "largest first"
    );
    assert!(p.basis.contains("statutory"));
    // the lines add up to the totals, month by month
    for i in 0..3 {
        assert_eq!(
            p.expenses.iter().map(|l| l.months[i].minor()).sum::<i64>(),
            p.expenses_by_month[i].minor()
        );
    }
    // a narrower period only sees its own months; a bad one is refused
    let q = profit_and_loss(t.conn(), cur("USD"), "2026-02-01", "2026-02-28").unwrap();
    assert_eq!(
        (q.income_total.minor(), q.expenses_total.minor()),
        (40_000, 12_000)
    );
    assert!(profit_and_loss(t.conn(), cur("USD"), "2026-03-01", "2026-01-01").is_err());
    assert!(
        profit_and_loss(t.conn(), cur("USD"), "2020-01-01", "2026-03-01").is_err(),
        "more than 5 years"
    );
    // agrees with the general reports module on the same classification
    let r = reports::run(
        t.conn(),
        &reports::ReportRequest {
            kind: "income_expense".into(),
            from: "2026-01-01".into(),
            to: "2026-03-31".into(),
            filters: reports::Filters {
                classification: Some("business".into()),
                ..Default::default()
            },
            budget_id: None,
            period_key: None,
        },
        cur("USD"),
    )
    .unwrap();
    let text = serde_json::to_string(&r.rows).unwrap();
    assert!(
        text.contains("190000") || text.contains("1900.00"),
        "{text}"
    );
}

#[test]
fn foreign_currency_is_valued_at_month_end_and_never_guessed() {
    let mut t = setup();
    quarter(&mut t);
    let eur = t.account(
        "Euro bank",
        AccountKind::Asset,
        "checking",
        "EUR",
        Some(500_000),
    );
    let travel = t.category("Travel");
    let m = |minor: i64| Money::new(cur("EUR"), minor);
    tx::record_expense(
        t.conn(),
        &tx::CategorizedTx {
            meta: biz("2026-02-10"),
            account_id: eur,
            splits: vec![Split {
                category_id: travel,
                amount: m(1_000),
                memo: String::new(),
            }],
        },
    )
    .unwrap();
    let p = profit_and_loss(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    assert_eq!(p.missing_rates, vec!["EUR->USD".to_string()]);
    assert_eq!(
        p.expenses_total.minor(),
        47_000,
        "the euro expense is left out, not valued at 1:1"
    );
    rates::set_rate(
        t.conn(),
        cur("EUR"),
        cur("USD"),
        dec("1.10"),
        "2026-01-31",
        "manual",
    )
    .unwrap();
    let p = profit_and_loss(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    assert!(p.missing_rates.is_empty());
    assert_eq!(p.expenses_total.minor(), 47_000 + 1_100);
    assert_eq!(p.expenses_by_month[1].minor(), 12_000 + 1_100);
}

#[test]
fn fiscal_years_follow_the_workspace_start_month() {
    let mut t = setup();
    let f = fiscal_year(t.conn(), "2026-06-15").unwrap();
    assert_eq!(
        (f.from.as_str(), f.to.as_str(), f.label.as_str()),
        ("2026-01-01", "2026-12-31", "2026")
    );
    t.conn()
        .execute("UPDATE workspace SET fiscal_year_start_month = 4", [])
        .unwrap();
    let a = fiscal_year(t.conn(), "2026-03-15").unwrap();
    assert_eq!(
        (a.from.as_str(), a.to.as_str(), a.label.as_str()),
        ("2025-04-01", "2026-03-31", "FY 2025–2026")
    );
    let b = fiscal_year(t.conn(), "2026-04-01").unwrap();
    assert_eq!(
        (b.from.as_str(), b.to.as_str()),
        ("2026-04-01", "2027-03-31")
    );
    t.conn()
        .execute("UPDATE workspace SET fiscal_year_start_month = 2", [])
        .unwrap();
    assert_eq!(
        fiscal_year(t.conn(), "2024-02-29").unwrap().to,
        "2025-01-31"
    );
    assert!(fiscal_year(t.conn(), "2026-13-01").is_err());
}

#[test]
fn receivables_aging_buckets_by_days_past_due() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let cat = t.category("Consulting");
    let a = client(&mut t, "Alpha", Some(30));
    let b = client(&mut t, "Beta", Some(30));
    invoice(&mut t, a, "2026-01-30", "1", 10_000, None, cat); // due 03-01 => 30 days late at 03-31
    let y = invoice(&mut t, b, "2026-01-02", "1", 20_000, None, cat); // due 02-01 => 58 days late
    invoice(&mut t, b, "2026-03-16", "1", 5_000, None, cat); // due 04-15 => not yet due
    let z = invoice(&mut t, a, "2025-11-01", "1", 7_000, None, cat); // due 12-01 => 120 days late
    let paid = invoice(&mut t, a, "2026-01-01", "1", 1_000, None, cat);
    let voided = invoice(&mut t, a, "2026-01-01", "1", 2_000, None, cat);
    void_invoice(t.conn(), voided, "x", "2026-03-31").unwrap();
    create_draft(
        t.conn(),
        &DraftInput {
            client_id: a,
            currency: cur("USD"),
            issue_date: "2026-03-01".into(),
            due_date: None,
            notes: String::new(),
            lines: vec![LineInput {
                description: "draft".into(),
                quantity: "1".into(),
                unit_price: usd(99_999),
                tax_rate: None,
                tax_name: None,
                category_id: None,
            }],
        },
    )
    .unwrap();
    let pay = |t: &mut T, id: i64, amt: i64| {
        record_payment(
            t.conn(),
            &PaymentInput {
                invoice_id: id,
                date: "2026-03-20".into(),
                amount: usd(amt),
                account_id: chk,
                fee: None,
                note: String::new(),
            },
            "2026-03-31",
        )
        .unwrap()
    };
    pay(&mut t, paid, 1_000);
    pay(&mut t, y, 5_000); // balance 15,000
    let _ = z;
    let ag = receivables_aging(t.conn(), "2026-03-31").unwrap();
    let alpha = ag.rows.iter().find(|r| r.client_name == "Alpha").unwrap();
    let beta = ag.rows.iter().find(|r| r.client_name == "Beta").unwrap();
    assert_eq!(
        (
            alpha.d1_30.minor(),
            alpha.d90_plus.minor(),
            alpha.total.minor(),
            alpha.invoices
        ),
        (10_000, 7_000, 17_000, 2)
    );
    assert_eq!(
        (
            beta.current.minor(),
            beta.d31_60.minor(),
            beta.total.minor()
        ),
        (5_000, 15_000, 20_000)
    );
    assert_eq!(ag.totals.len(), 1);
    assert_eq!(
        ag.totals[0].total.minor(),
        37_000,
        "paid, voided and draft invoices are not receivables"
    );
    let buckets = [
        ag.totals[0].current,
        ag.totals[0].d1_30,
        ag.totals[0].d31_60,
        ag.totals[0].d61_90,
        ag.totals[0].d90_plus,
    ];
    assert_eq!(buckets.iter().map(|m| m.minor()).sum::<i64>(), 37_000);
    // the aging total equals what the ledger says is receivable
    let ar: i64 = t.conn().query_row("SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = 'receivable'", [], |r| r.get(0)).unwrap();
    assert_eq!(ar, 37_000);
}

#[test]
fn sales_tax_summary_excludes_voids_and_tracks_what_is_owed() {
    let mut t = setup();
    let (chk, consulting, acme) = quarter(&mut t);
    invoice(
        &mut t,
        acme,
        "2026-02-20",
        "1",
        10_000,
        Some("19"),
        consulting,
    ); // 1,900
    let v = invoice(
        &mut t,
        acme,
        "2026-02-21",
        "1",
        10_000,
        Some("19"),
        consulting,
    );
    void_invoice(t.conn(), v, "oops", "2026-02-22").unwrap();
    let s = sales_tax_summary(t.conn(), "2026-01-01", "2026-03-31", "2026-03-31").unwrap();
    assert_eq!(s.rows.len(), 2);
    let r7 = s.rows.iter().find(|r| r.rate == dec("7")).unwrap();
    let r19 = s.rows.iter().find(|r| r.rate == dec("19")).unwrap();
    assert_eq!(
        (r7.taxable.minor(), r7.tax.minor(), r7.invoices),
        (150_000, 10_500, 1)
    );
    assert_eq!(
        (r19.taxable.minor(), r19.tax.minor(), r19.invoices),
        (10_000, 1_900, 1),
        "the voided 19% invoice is not counted"
    );
    assert_eq!(
        s.payable[0].minor(),
        12_400,
        "owed to the tax authority = ledger balance of Sales tax payable"
    );
    // remitting tax to the authority reduces what is owed
    let tax_acct: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE subtype = 'sales_tax'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    tx::record_transfer(
        t.conn(),
        &tx::TransferTx {
            meta: biz("2026-03-31"),
            from_account: chk,
            to_account: tax_acct,
            amount: usd(10_500),
        },
    )
    .unwrap();
    let s = sales_tax_summary(t.conn(), "2026-01-01", "2026-03-31", "2026-03-31").unwrap();
    assert_eq!(s.payable[0].minor(), 1_900);
    // a period with no invoices has no rows
    assert!(
        sales_tax_summary(t.conn(), "2025-01-01", "2025-12-31", "2026-03-31")
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn tax_labels_organise_categories_and_flag_what_is_unlabelled() {
    let mut t = setup();
    quarter(&mut t);
    let consulting = t.category("Consulting");
    let office = t.category("Business expenses");
    let sw = t.category("Software subscriptions");
    let acct: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE subtype = 'checking' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        set_tax_label(t.conn(), acct, Some("x")).is_err(),
        "labels are for categories"
    );
    set_tax_label(t.conn(), consulting, Some("Gross receipts")).unwrap();
    set_tax_label(t.conn(), office, Some("Office expenses")).unwrap();
    set_tax_label(t.conn(), sw, Some("Office expenses")).unwrap();
    assert!(set_tax_label(t.conn(), sw, Some(&"x".repeat(81))).is_err());
    let s = tax_summary(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    assert_eq!(s.income.len(), 1);
    assert_eq!(
        (s.income[0].label.as_str(), s.income[0].total.minor()),
        ("Gross receipts", 190_000)
    );
    assert_eq!(s.expenses.len(), 1);
    assert_eq!(
        (
            s.expenses[0].label.as_str(),
            s.expenses[0].total.minor(),
            s.expenses[0].categories.len()
        ),
        ("Office expenses", 17_000, 2)
    );
    assert_eq!(s.unlabeled.len(), 1, "Travel was used but has no label");
    assert_eq!(s.unlabeled[0].1, "Travel");
    assert_eq!(
        s.net.minor(),
        190_000 - 17_000,
        "the net counts only labelled categories; the gap is listed, not hidden"
    );
    // relabel and clear
    set_tax_label(t.conn(), sw, Some("Software")).unwrap();
    assert_eq!(
        tax_summary(t.conn(), cur("USD"), "2026-01-01", "2026-03-31")
            .unwrap()
            .expenses
            .len(),
        2
    );
    set_tax_label(t.conn(), sw, None).unwrap();
    set_tax_label(t.conn(), sw, Some("  ")).unwrap();
    assert_eq!(
        list_tax_labels(t.conn())
            .unwrap()
            .iter()
            .find(|l| l.category_id == sw)
            .unwrap()
            .label,
        None
    );
    assert!(
        list_tax_labels(t.conn())
            .unwrap()
            .iter()
            .all(|l| l.name != "Uncategorized income"),
        "system categories are not offered"
    );
}

#[test]
fn overview_agrees_with_the_reports_it_summarises() {
    let mut t = setup();
    let (_, consulting, acme) = quarter(&mut t);
    let beta = client(&mut t, "Beta", Some(10));
    invoice(&mut t, beta, "2026-03-10", "1", 70_000, None, consulting);
    create_draft(
        t.conn(),
        &DraftInput {
            client_id: beta,
            currency: cur("USD"),
            issue_date: "2026-03-20".into(),
            due_date: None,
            notes: String::new(),
            lines: vec![LineInput {
                description: "later".into(),
                quantity: "1".into(),
                unit_price: usd(1_000),
                tax_rate: None,
                tax_name: None,
                category_id: None,
            }],
        },
    )
    .unwrap();
    let o = overview(t.conn(), cur("USD"), "2026-03-31").unwrap();
    let p = profit_and_loss(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    assert_eq!(o.fiscal_year.label, "2026");
    assert_eq!(o.ytd_income.minor(), p.income_total.minor());
    assert_eq!(o.ytd_income.minor(), 190_000 + 70_000);
    assert_eq!(o.ytd_expenses.minor(), 47_000);
    assert_eq!(
        o.ytd_profit.minor(),
        o.ytd_income.minor() - o.ytd_expenses.minor()
    );
    assert_eq!(
        o.month_income.minor(),
        70_000,
        "March: the 70,000 invoice (the 20,000 one was voided)"
    );
    assert_eq!(o.month_expenses.minor(), 30_000);
    assert_eq!((o.draft_count, o.open_count), (1, 3));
    assert_eq!(o.receivable[0].minor(), 150_000 + 10_500 + 40_000 + 70_000);
    assert!(o.overdue_count >= 2 && o.overdue[0].minor() >= 150_000 + 10_500 + 40_000 - 1);
    assert_eq!(o.sales_tax_payable[0].minor(), 10_500);
    assert_eq!(o.top_clients[0].name, "Acme");
    assert_eq!(o.top_clients[0].invoiced.minor(), 150_000 + 10_500 + 40_000);
    assert_eq!(o.top_clients[1].name, "Beta");
    let _ = acme;
}

#[test]
fn accountant_exports_are_business_only_balanced_and_injection_safe() {
    let mut t = setup();
    let (chk, _, acme) = quarter(&mut t);
    let sw = t.category("Software subscriptions");
    let mut m = biz("2026-03-20");
    m.payee = Some("=HYPERLINK(\"http://evil\")".into());
    m.memo = "+cmd|' /C calc'!A0".into();
    tx::record_expense(t.conn(), &single(m, chk, sw, usd(1_234))).unwrap();
    let csv = accountant::general_ledger_csv(t.conn(), "2026-01-01", "2026-03-31").unwrap();
    let mut lines = csv.lines();
    assert!(lines.next().unwrap().starts_with("Date,Entry,Type,Payee"));
    assert!(
        !csv.contains("99999") && !csv.contains("999.99"),
        "personal entries are not in a business export"
    );
    assert!(
        csv.contains("'=HYPERLINK") && csv.contains("'+cmd"),
        "formula cells are neutralised"
    );
    assert!(!csv.contains(",=HYPERLINK") && !csv.contains(",+cmd"));
    // debits equal credits for the whole export, and for every entry
    let mut per_entry: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    for l in csv.lines().skip(1) {
        let cols = parse_csv_line(l);
        let num = |s: &str| {
            if s.is_empty() {
                0
            } else {
                (s.parse::<rust_decimal::Decimal>().unwrap() * rust_decimal::Decimal::from(100))
                    .round()
                    .to_string()
                    .parse::<i64>()
                    .unwrap()
            }
        };
        let e = per_entry.entry(cols[1].clone()).or_default();
        e.0 += num(&cols[8]);
        e.1 += num(&cols[9]);
    }
    assert!(!per_entry.is_empty());
    assert!(
        per_entry.values().all(|(d, c)| d == c),
        "every entry balances in the export"
    );
    assert_eq!(
        accountant::general_ledger_csv(t.conn(), "2030-01-01", "2030-12-31")
            .unwrap()
            .lines()
            .count(),
        1,
        "an empty period is just the header"
    );
    assert!(accountant::general_ledger_csv(t.conn(), "2026-13-01", "2026-12-31").is_err());

    let pay = record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: 1,
            date: "2026-03-10".into(),
            amount: usd(20_000),
            account_id: chk,
            fee: Some(usd(500)),
            note: String::new(),
        },
        "2026-03-31",
    );
    assert!(pay.is_ok());
    let book = accountant::workbook(
        t.conn(),
        cur("USD"),
        "2026-01-01",
        "2026-03-31",
        "2026-03-31",
    )
    .unwrap();
    assert_eq!(&book[..2], b"PK");
    assert!(book.len() > 3_000);
    let _ = acme;
}

fn parse_csv_line(l: &str) -> Vec<String> {
    let (mut out, mut cur, mut q) = (vec![], String::new(), false);
    let mut it = l.chars().peekable();
    while let Some(c) = it.next() {
        match (c, q) {
            ('"', true) if it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            ('"', _) => q = !q,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}
