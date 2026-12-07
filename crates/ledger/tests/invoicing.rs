#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 5a: business profile, clients, tax rates and invoices.
mod common;
use common::*;
use finance_core::Money;
use ledger::business::*;
use ledger::invoicing::*;
use ledger::*;
use proptest::prelude::{prop_assert, prop_assert_eq, proptest, ProptestConfig};

fn client(t: &mut T, name: &str, terms: Option<i64>) -> i64 {
    create_client(
        t.conn(),
        &ClientInput {
            name: name.into(),
            email: "ap@example.com".into(),
            phone: String::new(),
            address: "1 Main St\nTown".into(),
            tax_id: "TX-1".into(),
            currency: None,
            terms_days: terms,
            notes: String::new(),
        },
    )
    .unwrap()
}

fn line(desc: &str, qty: &str, price: i64, rate: Option<&str>, cat: Option<i64>) -> LineInput {
    LineInput {
        description: desc.into(),
        quantity: qty.into(),
        unit_price: usd(price),
        tax_rate: rate.map(Into::into),
        tax_name: rate.map(|_| "VAT".into()),
        category_id: cat,
    }
}

fn draft(client_id: i64, date: &str, lines: Vec<LineInput>) -> DraftInput {
    DraftInput {
        client_id,
        currency: cur("USD"),
        issue_date: date.into(),
        due_date: None,
        notes: String::new(),
        lines,
    }
}

fn bal(t: &mut T, subtype: &str, c: &str) -> i64 {
    t.conn()
        .query_row(
            "SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = ?1 AND a.currency = ?2",
            [subtype, c],
            |r| r.get(0),
        )
        .unwrap()
}

fn sound(t: &mut T) {
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn totals_are_exact_and_tax_is_computed_per_rate() {
    // 10 x 150.00 + 1 x 49.99 at 7%, plus an untaxed 100.00 setup fee
    let t = compute_totals(
        cur("USD"),
        &[
            line("Consulting", "10", 15_000, Some("7"), None),
            line("Hosting", "1", 4_999, Some("7"), None),
            line("Setup", "1", 10_000, None, None),
        ],
    )
    .unwrap();
    assert_eq!(
        t.nets.iter().map(|m| m.minor()).collect::<Vec<_>>(),
        vec![150_000, 4_999, 10_000]
    );
    assert_eq!(t.subtotal.minor(), 164_999);
    assert_eq!(t.tax_lines.len(), 1);
    assert_eq!(t.tax_lines[0].taxable.minor(), 154_999);
    assert_eq!(
        t.tax.minor(),
        10_850,
        "154,999 x 7% = 10,849.93 rounds to 10,850"
    );
    assert_eq!(t.total.minor(), 175_849);
    // tax is on the group, not per line: three 1.05 lines at 10% => 31.5 -> 32 (half-even), not 3 x round(10.5)=30
    let g = compute_totals(
        cur("USD"),
        &[
            line("a", "1", 105, Some("10"), None),
            line("b", "1", 105, Some("10"), None),
            line("c", "1", 105, Some("10"), None),
        ],
    )
    .unwrap();
    assert_eq!(g.tax.minor(), 32);
    // quantities with decimals round half-even on the line: 0.3333 x 3.00 = 0.9999 -> 1.00
    let q = compute_totals(cur("USD"), &[line("part", "0.3333", 300, None, None)]).unwrap();
    assert_eq!(q.total.minor(), 100);
    let h = compute_totals(cur("USD"), &[line("half", "2.5", 1_001, None, None)]).unwrap();
    assert_eq!(
        h.total.minor(),
        2_502,
        "2,502.5 rounds to the even neighbour"
    );
    // two different rates are two groups
    let m = compute_totals(
        cur("USD"),
        &[
            line("a", "1", 10_000, Some("7"), None),
            line("b", "1", 10_000, Some("19"), None),
        ],
    )
    .unwrap();
    assert_eq!(m.tax_lines.len(), 2);
    assert_eq!(m.tax.minor(), 700 + 1_900);
}

#[test]
fn lines_are_validated_without_guessing() {
    let ok = line("x", "1", 100, None, None);
    for (q, p) in [
        ("0", 100),
        ("-1", 100),
        ("1e2", 100),
        ("1.00001", 100),
        ("", 100),
        ("abc", 100),
    ] {
        assert!(
            compute_totals(
                cur("USD"),
                &[LineInput {
                    quantity: q.into(),
                    unit_price: usd(p),
                    ..ok.clone()
                }]
            )
            .is_err(),
            "{q}"
        );
    }
    assert!(compute_totals(cur("USD"), &[]).is_err(), "no lines");
    assert!(compute_totals(
        cur("USD"),
        &[LineInput {
            description: " ".into(),
            ..ok.clone()
        }]
    )
    .is_err());
    assert!(
        compute_totals(
            cur("USD"),
            &[LineInput {
                unit_price: Money::new(cur("EUR"), 100),
                ..ok.clone()
            }]
        )
        .is_err(),
        "currency"
    );
    assert!(compute_totals(
        cur("USD"),
        &[LineInput {
            tax_rate: Some("101".into()),
            ..ok.clone()
        }]
    )
    .is_err());
    assert!(compute_totals(
        cur("USD"),
        &[LineInput {
            tax_rate: Some("-1".into()),
            ..ok.clone()
        }]
    )
    .is_err());
    assert!(compute_totals(
        cur("USD"),
        &[LineInput {
            tax_rate: Some("5.12345".into()),
            ..ok.clone()
        }]
    )
    .is_err());
    assert!(
        compute_totals(cur("USD"), &[line("free", "1", 0, None, None)]).is_err(),
        "total must be positive"
    );
    assert!(
        compute_totals(
            cur("USD"),
            &[
                line("a", "1", 100, None, None),
                line("discount", "1", -100, None, None)
            ]
        )
        .is_err(),
        "a discount that cancels everything"
    );
    assert!(
        compute_totals(
            cur("USD"),
            &[
                line("a", "1", 1_000, None, None),
                line("discount", "1", -100, None, None)
            ]
        )
        .is_ok(),
        "discount lines are allowed"
    );
    assert!(
        compute_totals(cur("USD"), &vec![ok.clone(); 101]).is_err(),
        "too many lines"
    );
}

#[test]
fn issuing_posts_receivable_income_and_tax_and_payments_never_count_as_income_twice() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let consulting = t.category("Consulting");
    let acme = client(&mut t, "Acme Ltd", Some(14));
    let nw0 = balances::net_worth(t.conn(), cur("USD"), "2026-12-31")
        .unwrap()
        .net_worth
        .minor();

    let id = create_draft(
        t.conn(),
        &draft(
            acme,
            "2026-03-01",
            vec![
                line("Consulting", "10", 15_000, Some("7"), Some(consulting)),
                line("Hosting", "1", 4_999, Some("7"), None),
                line("Setup", "1", 10_000, None, None),
            ],
        ),
    )
    .unwrap();
    // a draft is only a document
    assert_eq!(bal(&mut t, "receivable", "USD"), 0);
    let d = get(t.conn(), id, "2026-03-01").unwrap();
    assert_eq!(
        (d.status.as_str(), d.number.clone(), d.total.minor()),
        ("draft", None, 175_849)
    );
    assert_eq!(d.due_date, "2026-03-15", "the client's 14-day terms");

    let inv = issue(t.conn(), id, "2026-03-01").unwrap();
    assert_eq!(inv.number.as_deref(), Some("INV-0001"));
    assert_eq!(inv.status, "unpaid");
    assert_eq!(bal(&mut t, "receivable", "USD"), 175_849);
    assert_eq!(
        bal(&mut t, "sales_tax", "USD"),
        -10_850,
        "sales tax collected is owed to the authority"
    );
    let income: i64 = t.conn().query_row("SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.kind = 'income'", [], |r| r.get(0)).unwrap();
    assert_eq!(income, -164_999, "income is the subtotal, never the tax");
    let cat: i64 = t
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(amount_minor),0) FROM postings WHERE account_id = ?1",
            [consulting],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cat, -150_000, "the line's own category");
    assert_eq!(
        balances::net_worth(t.conn(), cur("USD"), "2026-12-31")
            .unwrap()
            .net_worth
            .minor(),
        nw0 + 164_999,
        "net worth rises by the net sale, not the tax"
    );
    let flow = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
    assert_eq!(flow.income.minor(), 164_999);
    let e = journal::get_entry(t.conn(), inv.entry_id.unwrap()).unwrap();
    assert_eq!(
        (
            e.classification.as_str(),
            e.payee.as_deref(),
            e.memo.as_str()
        ),
        ("business", Some("Acme Ltd"), "Invoice INV-0001")
    );
    sound(&mut t);

    // partial payment with a $30.00 processor fee
    let p1 = record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-03-10".into(),
            amount: usd(100_000),
            account_id: chk,
            fee: Some(usd(3_000)),
            note: "card".into(),
        },
        "2026-03-10",
    )
    .unwrap();
    assert_eq!(
        (p1.status.as_str(), p1.paid.minor(), p1.balance.minor()),
        ("partial", 100_000, 75_849)
    );
    assert_eq!(t.balance(chk).ledger.minor(), 100_000 + 97_000);
    assert_eq!(bal(&mut t, "receivable", "USD"), 75_849);
    let flow = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
    assert_eq!(
        flow.income.minor(),
        164_999,
        "receiving money is not income again"
    );
    assert_eq!(flow.expenses.minor(), 3_000, "only the fee is an expense");
    // overpaying is refused; paying the rest settles it
    assert!(record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-03-11".into(),
            amount: usd(75_850),
            account_id: chk,
            fee: None,
            note: String::new()
        },
        "2026-03-11"
    )
    .is_err());
    let paid = record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-03-12".into(),
            amount: usd(75_849),
            account_id: chk,
            fee: None,
            note: String::new(),
        },
        "2026-03-12",
    )
    .unwrap();
    assert_eq!(
        (paid.status.as_str(), paid.balance.minor(), paid.overdue),
        ("paid", 0, false)
    );
    assert_eq!(bal(&mut t, "receivable", "USD"), 0);
    assert!(
        record_payment(
            t.conn(),
            &PaymentInput {
                invoice_id: id,
                date: "2026-03-13".into(),
                amount: usd(1),
                account_id: chk,
                fee: None,
                note: String::new()
            },
            "2026-03-13"
        )
        .is_err(),
        "nothing owed"
    );
    sound(&mut t);

    // voiding a payment reopens the balance; an invoice with payments cannot be voided
    let pid = paid
        .payments
        .iter()
        .find(|p| p.date == "2026-03-12")
        .unwrap()
        .id;
    assert!(
        void_invoice(t.conn(), id, "oops", "2026-03-13").is_err(),
        "has payments"
    );
    assert!(void_payment(t.conn(), pid, " ", "2026-03-13").is_err());
    let re = void_payment(t.conn(), pid, "bounced", "2026-03-13").unwrap();
    assert_eq!(
        (re.status.as_str(), re.balance.minor()),
        ("partial", 75_849)
    );
    assert!(void_payment(t.conn(), pid, "again", "2026-03-13").is_err());
    let first = re.payments.iter().find(|p| !p.voided).unwrap().id;
    void_payment(t.conn(), first, "refunded", "2026-03-13").unwrap();
    let v = void_invoice(t.conn(), id, "wrong client", "2026-03-14").unwrap();
    assert_eq!(
        (v.status.as_str(), v.balance.minor()),
        ("void", v.total.minor())
    );
    assert_eq!(v.void_reason, "wrong client");
    for st in ["receivable", "sales_tax"] {
        assert_eq!(bal(&mut t, st, "USD"), 0, "{st}");
    }
    // regression: the reversal of a business entry is business too, so business-only reports net to zero
    let biz_income: i64 = t
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id JOIN journal_entries e ON e.id = p.entry_id
             WHERE a.kind = 'income' AND e.classification = 'business'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        biz_income, 0,
        "a voided invoice leaves no business income behind"
    );
    assert_eq!(
        t.balance(chk).ledger.minor(),
        100_000,
        "all money back where it started"
    );
    assert_eq!(
        balances::net_worth(t.conn(), cur("USD"), "2026-12-31")
            .unwrap()
            .net_worth
            .minor(),
        nw0
    );
    assert!(void_invoice(t.conn(), id, "twice", "2026-03-14").is_err());
    sound(&mut t);
    // the number is never reused
    let id2 = create_draft(
        t.conn(),
        &draft(
            acme,
            "2026-04-01",
            vec![line("again", "1", 1_000, None, None)],
        ),
    )
    .unwrap();
    assert_eq!(
        issue(t.conn(), id2, "2026-04-01")
            .unwrap()
            .number
            .as_deref(),
        Some("INV-0002")
    );
}

#[test]
fn drafts_are_editable_and_issued_invoices_are_immutable() {
    let mut t = setup();
    let c = client(&mut t, "Beta", None);
    let id = create_draft(
        t.conn(),
        &draft(c, "2026-03-01", vec![line("one", "1", 1_000, None, None)]),
    )
    .unwrap();
    update_draft(
        t.conn(),
        id,
        &draft(
            c,
            "2026-03-02",
            vec![line("two", "2", 1_000, Some("10"), None)],
        ),
    )
    .unwrap();
    let d = get(t.conn(), id, "2026-03-02").unwrap();
    assert_eq!(
        (d.lines.len(), d.total.minor(), d.issue_date.as_str()),
        (1, 2_200, "2026-03-02")
    );
    assert_eq!(d.due_date, "2026-04-01", "the business default of 30 days");
    delete_draft(t.conn(), id).unwrap();
    assert!(get(t.conn(), id, "2026-03-02").is_err());

    let id = create_draft(
        t.conn(),
        &draft(c, "2026-03-01", vec![line("one", "1", 1_000, None, None)]),
    )
    .unwrap();
    issue(t.conn(), id, "2026-03-01").unwrap();
    assert!(matches!(
        update_draft(
            t.conn(),
            id,
            &draft(c, "2026-03-01", vec![line("x", "1", 5, None, None)])
        ),
        Err(LedgerError::Protected(_))
    ));
    assert!(matches!(
        delete_draft(t.conn(), id),
        Err(LedgerError::Protected(_))
    ));
    assert!(
        matches!(
            issue(t.conn(), id, "2026-03-01"),
            Err(LedgerError::Protected(_))
        ),
        "issuing twice would post twice"
    );
    assert_eq!(bal(&mut t, "receivable", "USD"), 1_000);
}

#[test]
fn draft_validation() {
    let mut t = setup();
    let c = client(&mut t, "Gamma", None);
    let food = t.category("Food and groceries");
    let mk = |f: &dyn Fn(&mut DraftInput)| {
        let mut d = draft(c, "2026-03-01", vec![line("x", "1", 1_000, None, None)]);
        f(&mut d);
        d
    };
    assert!(
        create_draft(t.conn(), &mk(&|d| d.lines[0].category_id = Some(food))).is_err(),
        "expense category on an invoice line"
    );
    assert!(
        create_draft(t.conn(), &mk(&|d| d.due_date = Some("2026-02-01".into()))).is_err(),
        "due before issue"
    );
    assert!(create_draft(t.conn(), &mk(&|d| d.issue_date = "2026-02-30".into())).is_err());
    assert!(create_draft(t.conn(), &mk(&|d| d.client_id = 999)).is_err());
    assert!(create_draft(t.conn(), &mk(&|d| d.notes = "x".repeat(2001))).is_err());
    set_client_archived(t.conn(), c, true).unwrap();
    assert!(
        create_draft(t.conn(), &mk(&|_| {})).is_err(),
        "archived client"
    );
    set_client_archived(t.conn(), c, false).unwrap();
    assert!(create_draft(t.conn(), &mk(&|_| {})).is_ok());
}

#[test]
fn overdue_is_derived_from_the_due_date_and_what_is_still_owed() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let c = client(&mut t, "Delta", Some(14));
    let id = create_draft(
        t.conn(),
        &draft(c, "2026-03-01", vec![line("x", "1", 10_000, None, None)]),
    )
    .unwrap();
    issue(t.conn(), id, "2026-03-01").unwrap();
    let on_time = get(t.conn(), id, "2026-03-15").unwrap();
    assert!(!on_time.overdue, "due today is not overdue yet");
    let late = get(t.conn(), id, "2026-04-20").unwrap();
    assert_eq!((late.overdue, late.days_overdue), (true, 36));
    let rows = list(
        t.conn(),
        &ListFilter {
            status: Some("overdue".into()),
            ..Default::default()
        },
        "2026-04-20",
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        list(
            t.conn(),
            &ListFilter {
                status: Some("overdue".into()),
                ..Default::default()
            },
            "2026-03-10"
        )
        .unwrap()
        .len(),
        0
    );
    record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-04-20".into(),
            amount: usd(10_000),
            account_id: chk,
            fee: None,
            note: String::new(),
        },
        "2026-04-20",
    )
    .unwrap();
    assert!(
        !get(t.conn(), id, "2026-04-21").unwrap().overdue,
        "paid invoices are never overdue"
    );
    assert_eq!(
        list(
            t.conn(),
            &ListFilter {
                status: Some("paid".into()),
                ..Default::default()
            },
            "2026-04-21"
        )
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        list(
            t.conn(),
            &ListFilter {
                status: Some("open".into()),
                ..Default::default()
            },
            "2026-04-21"
        )
        .unwrap()
        .len(),
        0
    );
    assert!(list(
        t.conn(),
        &ListFilter {
            status: Some("nonsense".into()),
            ..Default::default()
        },
        "2026-04-21"
    )
    .is_err());
}

#[test]
fn payments_are_validated() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let eur = t.account("Euro bank", AccountKind::Asset, "checking", "EUR", Some(0));
    let card = t.account("Visa", AccountKind::Liability, "credit_card", "USD", None);
    let c = client(&mut t, "Epsilon", None);
    let id = create_draft(
        t.conn(),
        &draft(c, "2026-03-05", vec![line("x", "1", 10_000, None, None)]),
    )
    .unwrap();
    let mk = |acct: i64, amt: Money, date: &str, fee: Option<Money>| PaymentInput {
        invoice_id: id,
        date: date.into(),
        amount: amt,
        account_id: acct,
        fee,
        note: String::new(),
    };
    assert!(
        record_payment(
            t.conn(),
            &mk(chk, usd(1_000), "2026-03-06", None),
            "2026-03-06"
        )
        .is_err(),
        "a draft cannot be paid"
    );
    issue(t.conn(), id, "2026-03-05").unwrap();
    assert!(
        record_payment(
            t.conn(),
            &mk(chk, usd(1_000), "2026-03-01", None),
            "2026-03-06"
        )
        .is_err(),
        "before the invoice date"
    );
    assert!(
        record_payment(
            t.conn(),
            &mk(eur, usd(1_000), "2026-03-06", None),
            "2026-03-06"
        )
        .is_err(),
        "account in another currency"
    );
    assert!(
        record_payment(
            t.conn(),
            &mk(card, usd(1_000), "2026-03-06", None),
            "2026-03-06"
        )
        .is_err(),
        "not an asset account"
    );
    let ar: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE subtype = 'receivable'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        record_payment(
            t.conn(),
            &mk(ar, usd(1_000), "2026-03-06", None),
            "2026-03-06"
        )
        .is_err(),
        "cannot pay into the receivable itself"
    );
    assert!(record_payment(
        t.conn(),
        &mk(chk, Money::new(cur("EUR"), 1_000), "2026-03-06", None),
        "2026-03-06"
    )
    .is_err());
    assert!(record_payment(t.conn(), &mk(chk, usd(0), "2026-03-06", None), "2026-03-06").is_err());
    assert!(
        record_payment(
            t.conn(),
            &mk(chk, usd(1_000), "2026-03-06", Some(usd(1_000))),
            "2026-03-06"
        )
        .is_err(),
        "fee must be less than the payment"
    );
    assert!(record_payment(
        t.conn(),
        &mk(chk, usd(1_000), "2026-03-06", Some(usd(-1))),
        "2026-03-06"
    )
    .is_err());
    assert!(record_payment(
        t.conn(),
        &mk(chk, usd(1_000), "2026-13-06", None),
        "2026-03-06"
    )
    .is_err());
    assert_eq!(
        bal(&mut t, "receivable", "USD"),
        10_000,
        "failed attempts changed nothing"
    );
    sound(&mut t);
}

#[test]
fn each_currency_gets_its_own_receivable_and_tax_accounts() {
    let mut t = setup();
    let usd_bank = t.checking("USD bank", 0);
    let eur_bank = t.account("EUR bank", AccountKind::Asset, "checking", "EUR", Some(0));
    let c = client(&mut t, "Zeta", None);
    let eur_line = LineInput {
        unit_price: Money::new(cur("EUR"), 20_000),
        ..line("work", "1", 0, Some("19"), None)
    };
    let id = create_draft(
        t.conn(),
        &DraftInput {
            currency: cur("EUR"),
            ..draft(c, "2026-03-01", vec![eur_line])
        },
    )
    .unwrap();
    let inv = issue(t.conn(), id, "2026-03-01").unwrap();
    assert_eq!((inv.total.minor(), inv.currency.code()), (23_800, "EUR"));
    assert_eq!(bal(&mut t, "receivable", "EUR"), 23_800);
    assert_eq!(bal(&mut t, "receivable", "USD"), 0);
    assert_eq!(bal(&mut t, "sales_tax", "EUR"), -3_800);
    let names: Vec<String> = {
        let mut s = t.conn().prepare("SELECT name FROM accounts WHERE is_system = 1 AND subtype IN ('receivable','sales_tax') ORDER BY name").unwrap();
        s.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    };
    assert_eq!(
        names,
        vec!["Accounts receivable (EUR)", "Sales tax payable (EUR)"]
    );
    assert!(record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-03-05".into(),
            amount: Money::new(cur("EUR"), 1_000),
            account_id: usd_bank,
            fee: None,
            note: String::new()
        },
        "2026-03-05"
    )
    .is_err());
    record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: id,
            date: "2026-03-05".into(),
            amount: Money::new(cur("EUR"), 23_800),
            account_id: eur_bank,
            fee: None,
            note: String::new(),
        },
        "2026-03-05",
    )
    .unwrap();
    sound(&mut t);
    // system accounts cannot be edited or archived through the normal account functions
    let ar: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE name = 'Accounts receivable (EUR)'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(accounts::set_archived(t.conn(), ar, true).is_err());
}

#[test]
fn the_printable_invoice_is_escaped_and_script_free() {
    let mut t = setup();
    let c = create_client(
        t.conn(),
        &ClientInput {
            name: "Evil <script>alert(1)</script> & Co".into(),
            email: String::new(),
            phone: String::new(),
            address: "<img src=x onerror=alert(2)>".into(),
            tax_id: String::new(),
            currency: None,
            terms_days: None,
            notes: String::new(),
        },
    )
    .unwrap();
    let mut p = get_profile(t.conn()).unwrap();
    p.legal_name = "My <b>Biz</b>".into();
    p.payment_instructions = "IBAN 123\n<script>x</script>".into();
    set_profile(t.conn(), &p).unwrap();
    let id = create_draft(
        t.conn(),
        &draft(
            c,
            "2026-03-01",
            vec![line(
                "<script>steal()</script> design",
                "2",
                123_456,
                Some("7"),
                None,
            )],
        ),
    )
    .unwrap();
    let draft_html = html(t.conn(), id, "2026-03-01").unwrap();
    assert!(draft_html.contains("DRAFT"));
    issue(t.conn(), id, "2026-03-01").unwrap();
    let h = html(t.conn(), id, "2026-03-01").unwrap();
    assert!(h.contains("INV-0001") && h.contains("UNPAID"));
    assert!(
        !h.contains("<script") && !h.contains("<img") && !h.contains("<b>Biz"),
        "everything the user typed is escaped"
    );
    assert!(h.contains("&lt;script&gt;steal()"));
    assert!(h.contains("Content-Security-Policy") && h.contains("default-src 'none'"));
    assert!(
        h.contains("2,469.12 USD"),
        "money is grouped and exact: 2 x 1,234.56"
    );
    assert!(
        h.contains("172.84 USD"),
        "7% of 2,469.12 = 172.8384 -> 172.84"
    );
}

#[test]
fn profile_numbering_and_validation() {
    let mut t = setup();
    let c = client(&mut t, "Eta", None);
    let mut p = get_profile(t.conn()).unwrap();
    assert_eq!(
        (
            p.invoice_prefix.as_str(),
            p.invoice_next_number,
            p.default_terms_days
        ),
        ("INV-", 1, 30)
    );
    p.invoice_prefix = "ACME/".into();
    assert!(set_profile(t.conn(), &p).is_err(), "no slashes");
    p.invoice_prefix = "A B".into();
    assert!(set_profile(t.conn(), &p).is_err(), "no spaces");
    p.invoice_prefix = "A-".into();
    p.invoice_next_number = 42;
    p.email = "not an email".into();
    assert!(set_profile(t.conn(), &p).is_err());
    p.email = "me@example.com".into();
    p.default_terms_days = 400;
    assert!(set_profile(t.conn(), &p).is_err());
    p.default_terms_days = 15;
    set_profile(t.conn(), &p).unwrap();
    let id = create_draft(
        t.conn(),
        &draft(c, "2026-03-01", vec![line("x", "1", 100, None, None)]),
    )
    .unwrap();
    assert_eq!(
        issue(t.conn(), id, "2026-03-01").unwrap().number.as_deref(),
        Some("A-0042")
    );
    assert_eq!(get_profile(t.conn()).unwrap().invoice_next_number, 43);
    // moving the counter back onto an issued number is refused
    p.invoice_next_number = 42;
    assert!(set_profile(t.conn(), &p).is_err());
}

#[test]
fn clients_and_tax_rates() {
    let mut t = setup();
    let a = client(&mut t, "Acme", None);
    assert!(
        create_client(
            t.conn(),
            &ClientInput {
                name: "acme".into(),
                email: String::new(),
                phone: String::new(),
                address: String::new(),
                tax_id: String::new(),
                currency: None,
                terms_days: None,
                notes: String::new()
            }
        )
        .is_err(),
        "names are unique, case-insensitively"
    );
    assert!(create_client(
        t.conn(),
        &ClientInput {
            name: " ".into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: None,
            notes: String::new()
        }
    )
    .is_err());
    assert!(create_client(
        t.conn(),
        &ClientInput {
            name: "Bad terms".into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: Some(500),
            notes: String::new()
        }
    )
    .is_err());
    assert!(create_client(
        t.conn(),
        &ClientInput {
            name: "Bad mail".into(),
            email: "nope".into(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: None,
            notes: String::new()
        }
    )
    .is_err());
    update_client(
        t.conn(),
        a,
        &ClientInput {
            name: "Acme Corp".into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: Some(cur("EUR")),
            terms_days: Some(7),
            notes: "vip".into(),
        },
    )
    .unwrap();
    let got = get_client(t.conn(), a).unwrap();
    assert_eq!(
        (
            got.name.as_str(),
            got.currency.map(|c| c.code().to_string()),
            got.terms_days
        ),
        ("Acme Corp", Some("EUR".to_string()), Some(7))
    );
    set_client_archived(t.conn(), a, true).unwrap();
    assert!(list_clients(t.conn(), false).unwrap().is_empty());
    assert_eq!(list_clients(t.conn(), true).unwrap().len(), 1);
    assert!(update_client(
        t.conn(),
        999,
        &ClientInput {
            name: "x".into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: None,
            notes: String::new()
        }
    )
    .is_err());

    create_tax_rate(t.conn(), "VAT", "7").unwrap();
    create_tax_rate(t.conn(), "Sales tax", "8.25").unwrap();
    assert!(
        create_tax_rate(t.conn(), "vat", "7").is_err(),
        "unique names"
    );
    for bad in ["", "abc", "-1", "101", "1e1", "5.12345", "7%", " "] {
        assert!(create_tax_rate(t.conn(), "x", bad).is_err(), "{bad:?}");
    }
    let rates = list_tax_rates(t.conn(), false).unwrap();
    assert_eq!(
        rates.iter().map(|r| r.rate.to_string()).collect::<Vec<_>>(),
        vec!["8.25", "7"]
    );
    set_tax_rate_archived(t.conn(), rates[0].id, true).unwrap();
    assert_eq!(list_tax_rates(t.conn(), false).unwrap().len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn whatever_the_lines_the_ledger_matches_the_invoice_exactly(
        lines in proptest::collection::vec((1u32..50_000, 1i64..2_000_000, proptest::option::of(0u32..2500)), 1..8),
        pay_pct in 1i64..100,
    ) {
        let mut t = setup();
        let chk = t.checking("Checking", 0);
        let c = client(&mut t, "Prop", None);
        let ls: Vec<LineInput> = lines.iter().enumerate().map(|(i, (q, p, r))| {
            let rate = r.map(|x| rust_decimal::Decimal::new(i64::from(x), 2).to_string());
            LineInput { description: format!("l{i}"), quantity: rust_decimal::Decimal::new(i64::from(*q), 3).normalize().to_string().replace("-", ""), unit_price: usd(*p), tax_rate: rate, tax_name: None, category_id: None }
        }).collect();
        let id = match create_draft(t.conn(), &draft(c, "2026-03-01", ls)) { Ok(id) => id, Err(_) => return Ok(()) };
        let inv = issue(t.conn(), id, "2026-03-01").unwrap();
        prop_assert_eq!(inv.subtotal.minor() + inv.tax.minor(), inv.total.minor());
        prop_assert_eq!(inv.lines.iter().map(|l| l.net.minor()).sum::<i64>(), inv.subtotal.minor());
        prop_assert_eq!(inv.tax_lines.iter().map(|x| x.tax.minor()).sum::<i64>(), inv.tax.minor());
        prop_assert_eq!(bal(&mut t, "receivable", "USD"), inv.total.minor());
        prop_assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
        let pay = (inv.total.minor() * pay_pct / 100).max(1);
        let after = record_payment(t.conn(), &PaymentInput { invoice_id: id, date: "2026-03-02".into(), amount: usd(pay), account_id: chk, fee: None, note: String::new() }, "2026-03-02").unwrap();
        prop_assert_eq!(after.balance.minor(), inv.total.minor() - pay);
        prop_assert_eq!(bal(&mut t, "receivable", "USD"), after.balance.minor(), "ledger and invoice agree on what is owed");
    }
}
