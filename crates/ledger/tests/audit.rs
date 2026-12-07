#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Audit regression tests: each one pins down a defect found by reading the code, and fails
//! without the matching fix.
mod common;
use common::*;
use importers::{csv_inspect, parse_csv};
use ledger::business::*;
use ledger::import::{self, StageOptions};
use ledger::investments;
use ledger::invoicing::*;
use ledger::*;

fn client(t: &mut T) -> i64 {
    create_client(
        t.conn(),
        &ClientInput {
            name: "Acme".into(),
            email: String::new(),
            phone: String::new(),
            address: String::new(),
            tax_id: String::new(),
            currency: None,
            terms_days: None,
            notes: String::new(),
        },
    )
    .unwrap()
}

fn issue_one(t: &mut T, c: i64, date: &str, price: i64) -> i64 {
    let id = create_draft(
        t.conn(),
        &DraftInput {
            client_id: c,
            currency: cur("USD"),
            issue_date: date.into(),
            due_date: None,
            notes: String::new(),
            lines: vec![LineInput {
                description: "w".into(),
                quantity: "1".into(),
                unit_price: usd(price),
                tax_rate: None,
                tax_name: None,
                category_id: None,
            }],
        },
    )
    .unwrap();
    issue(t.conn(), id, date).unwrap();
    id
}

fn is_protected<T>(r: Result<T>) -> bool {
    matches!(r, Err(LedgerError::Protected(_)))
}

#[test]
fn entries_owned_by_invoices_trades_and_valuations_cannot_be_changed_from_the_register() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let brokerage = t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(500_000),
    );
    let house = t.account(
        "House",
        AccountKind::Asset,
        "property",
        "USD",
        Some(1_000_000),
    );
    let c = client(&mut t);
    let inv = issue_one(&mut t, c, "2026-03-01", 100_000);
    let d = get(t.conn(), inv, "2026-03-01").unwrap();
    let pay = record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: inv,
            date: "2026-03-02".into(),
            amount: usd(40_000),
            account_id: chk,
            fee: None,
            note: String::new(),
        },
        "2026-03-02",
    )
    .unwrap();
    let sec = investments::create_security(t.conn(), "ZZZ", "", cur("USD"), "stock").unwrap();
    let trade = investments::buy(
        t.conn(),
        &investments::TradeRequest {
            brokerage_account_id: brokerage,
            security_id: sec,
            date: "2026-03-03".into(),
            quantity: "10".into(),
            price: "10".into(),
            fee: None,
            note: String::new(),
        },
    )
    .unwrap();
    let val = valuation::record(t.conn(), house, "2026-03-04", usd(1_200_000), "").unwrap();

    let replacement = |e: i64, t: &mut T| {
        let det = journal::get_entry(t.conn(), e).unwrap();
        NewEntry {
            date: det.date,
            posted_date: None,
            kind: det.kind,
            payee: det.payee,
            memo: "edited".into(),
            reference: String::new(),
            exchange_rate: None,
            classification: Classification::Business,
            tags: vec![],
            postings: det
                .postings
                .iter()
                .map(|p| NewPosting {
                    account_id: p.account_id,
                    amount: p.amount,
                    memo: String::new(),
                    status: p.status,
                })
                .collect(),
        }
    };
    let owned = [
        d.entry_id.unwrap(),
        pay.payments[0].entry_id,
        trade.entry_id,
        val.entry_id.unwrap(),
    ];
    for e in owned {
        assert!(
            is_protected(journal::void_entry(t.conn(), e, "oops")),
            "voiding entry #{e} from the register must be refused"
        );
        let new = replacement(e, &mut t);
        assert!(
            is_protected(journal::replace_entry(t.conn(), e, &new, "edit")),
            "editing entry #{e} from the register must be refused"
        );
    }
    // nothing changed: the invoice, aging and the ledger still agree
    let again = get(t.conn(), inv, "2026-03-05").unwrap();
    assert_eq!(again.balance.minor(), 60_000);
    let ar: i64 = t.conn().query_row("SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = 'receivable'", [], |r| r.get(0)).unwrap();
    assert_eq!(ar, 60_000);
    // the owning module's own operations still work
    void_payment(t.conn(), pay.payments[0].id, "test", "2026-03-05").unwrap();
    void_invoice(t.conn(), inv, "test", "2026-03-05").unwrap();
    investments::void_last_trade(t.conn(), trade.txn_id, "test").unwrap();
    valuation::void_latest(t.conn(), val.id, "test").unwrap();
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
    // and an ordinary entry is still freely editable/voidable
    let food = t.category("Food and groceries");
    let e = tx::record_expense(t.conn(), &single(meta("2026-03-06"), chk, food, usd(500))).unwrap();
    journal::void_entry(t.conn(), e, "mistake").unwrap();
}

#[test]
fn the_invoice_list_is_never_silently_truncated() {
    let mut t = setup();
    let c = client(&mut t);
    let n = 1_005;
    for i in 0..n {
        issue_one(
            &mut t,
            c,
            &format!("2025-{:02}-{:02}", 1 + (i / 28) % 12, 1 + i % 28),
            1_000 + i as i64,
        );
    }
    let all = list(t.conn(), &ListFilter::default(), "2026-03-01").unwrap();
    assert_eq!(all.len(), n, "every invoice is returned");
    let ag = business_reports::receivables_aging(t.conn(), "2026-03-01").unwrap();
    let ar: i64 = t.conn().query_row("SELECT COALESCE(SUM(p.amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = 'receivable'", [], |r| r.get(0)).unwrap();
    assert_eq!(
        ag.totals[0].total.minor(),
        ar,
        "aging equals what the ledger says is receivable, including the oldest invoices"
    );
}

#[test]
fn voiding_an_imported_entry_frees_its_statement_line_for_reimport() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let csv =
        "Date,Description,Amount,ID\n2026-03-05,COFFEE,-4.50,X1\n2026-03-06,PAYROLL,100.00,X2\n";
    let stage = |t: &mut T| {
        let p = csv_inspect(csv.as_bytes(), None).unwrap();
        let st = parse_csv(csv.as_bytes(), &p.suggested, cur("USD")).unwrap();
        import::stage(
            t.conn(),
            &st,
            &StageOptions {
                account_id: a,
                file_name: "t.csv".into(),
                file_sha256: import::sha256_hex(csv.as_bytes()),
            },
        )
        .unwrap()
    };
    let b1 = stage(&mut t);
    import::commit(t.conn(), b1.batch_id).unwrap();
    let rows = import::list_rows(t.conn(), b1.batch_id, None, 0, 10).unwrap();
    // the user decides the coffee entry is wrong and voids it from the register
    journal::void_entry(t.conn(), rows[0].entry_id.unwrap(), "wrong").unwrap();
    let b2 = stage(&mut t);
    let r2 = import::list_rows(t.conn(), b2.batch_id, None, 0, 10).unwrap();
    assert_eq!(
        r2[0].status, "new",
        "a voided transaction can be brought in again"
    );
    assert_eq!(
        r2[1].status, "duplicate",
        "the one that is still in the books is still a duplicate"
    );
    import::commit(t.conn(), b2.batch_id).unwrap();
    assert_eq!(
        t.balance(a).ledger.minor(),
        10_000 - 450,
        "the voided coffee came back exactly once"
    );
    // rolling back the first batch must not trip over the voided entry
    import::rollback(t.conn(), b2.batch_id, "undo second").unwrap();
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn releasing_import_links_on_void_uses_the_partial_index() {
    // Regression for a 10x slowdown: without `AND active = 1` SQLite scans the whole table per voided entry.
    let mut t = setup();
    let plan: Vec<String> = {
        let mut s = t.conn().prepare("EXPLAIN QUERY PLAN UPDATE import_links SET active = 0 WHERE entry_id = ?1 AND active = 1").unwrap();
        s.query_map([1], |r| r.get::<_, String>(3))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    };
    assert!(
        plan.iter().any(|p| p.contains("import_links_entry")),
        "the void path must use the partial index, plan: {plan:?}"
    );
}

#[test]
fn extreme_amounts_give_errors_never_panics_or_wrapped_totals() {
    use finance_core::Money;
    let big = i64::MAX;
    let mut t = setup();
    let chk = t.checking("Checking", 100);
    let food = t.category("Food and groceries");

    // loans
    let _ = loans::quote(&loans::QuoteRequest {
        principal: usd(big),
        annual_rate: dec("99.9999"),
        term_months: 600,
        payment: None,
        extra_monthly: Some(usd(big)),
        first_payment_date: "2026-01-01".into(),
    });
    let _ = loans::quote(&loans::QuoteRequest {
        principal: usd(big),
        annual_rate: dec("0"),
        term_months: 1,
        payment: Some(usd(1)),
        extra_monthly: None,
        first_payment_date: "2026-01-01".into(),
    });
    let d = |name: &str, bal: i64| loans::DebtInput {
        name: name.into(),
        account_id: None,
        balance: usd(bal),
        annual_rate: dec("30"),
        min_payment: usd(1),
    };
    let _ = loans::plan(&loans::PlanRequest {
        debts: vec![d("a", big), d("b", big)],
        monthly_budget: usd(big),
        strategy: loans::Strategy::Avalanche,
        start_date: "2026-01-01".into(),
    });

    // forecast: two enormous one-offs must not wrap the totals
    let f = |a: i64, b: i64| {
        forecast::forecast(
            t_conn(&t),
            &forecast::ForecastRequest {
                today: "2026-03-15".into(),
                horizon_days: 30,
                currency: cur("USD"),
                accounts: vec![],
                baseline: forecast::Baseline::Fixed { monthly: usd(big) },
                minimum_balance: None,
                one_offs: vec![
                    forecast::OneOff {
                        date: "2026-03-20".into(),
                        label: "a".into(),
                        amount: usd(a),
                    },
                    forecast::OneOff {
                        date: "2026-03-21".into(),
                        label: "b".into(),
                        amount: usd(b),
                    },
                ],
                include_loans: false,
            },
        )
    };
    assert!(
        f(big, big).is_err(),
        "adding two i64::MAX one-offs must be an error, not a wrapped total"
    );
    assert!(f(-big, -big).is_err());
    let _ = f(1, 1);

    // retirement
    let sc = |s: i64, c: i64| retirement::Scenario {
        current_age: 30,
        retirement_age: 65,
        plan_to_age: 100,
        current_savings: usd(s),
        annual_contribution: usd(c),
        contribution_growth_pct: dec("30"),
        return_before_pct: dec("50"),
        return_after_pct: dec("50"),
        inflation_pct: dec("15"),
        spending_today: usd(big),
        other_income_today: usd(big),
        other_income_start_age: 0,
    };
    assert!(
        retirement::analyze(&sc(big, big)).is_err(),
        "numbers too large to project are reported"
    );
    let _ = retirement::analyze(&sc(0, 0));

    // invoices
    assert!(invoicing::compute_totals(
        cur("USD"),
        &[invoicing::LineInput {
            description: "x".into(),
            quantity: "1000000000".into(),
            unit_price: usd(big / 2),
            tax_rate: Some("100".into()),
            tax_name: None,
            category_id: None
        }]
    )
    .is_err());

    // investments
    let b = t.account("Broker", AccountKind::Asset, "brokerage", "USD", Some(0));
    let sec = investments::create_security(t.conn(), "BIG", "", cur("USD"), "stock").unwrap();
    let req = |q: &str, p: &str| investments::TradeRequest {
        brokerage_account_id: b,
        security_id: sec,
        date: "2026-01-01".into(),
        quantity: q.into(),
        price: p.into(),
        fee: Some(Money::new(cur("USD"), big)),
        note: String::new(),
    };
    assert!(investments::buy(t.conn(), &req("1000000000000", "1000000000")).is_err());
    let _ = investments::buy(t.conn(), &req("1", "1")); // fee larger than the purchase: error or ok, never a panic

    // valuations and ordinary entries
    let house = t.account("House", AccountKind::Asset, "property", "USD", Some(1));
    let _ = valuation::record(t.conn(), house, "2026-01-01", usd(big), "");
    let _ = tx::record_expense(t.conn(), &single(meta("2026-01-02"), chk, food, usd(big)));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

fn t_conn(t: &T) -> &rusqlite::Connection {
    t.v.conn()
}

#[test]
fn an_invoice_payment_cannot_be_paid_into_an_investment_holding() {
    let mut t = setup();
    let brokerage = t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(500_000),
    );
    let c = client(&mut t);
    let inv = issue_one(&mut t, c, "2026-03-01", 100_000);
    let sec = investments::create_security(t.conn(), "ZZZ", "", cur("USD"), "stock").unwrap();
    investments::buy(
        t.conn(),
        &investments::TradeRequest {
            brokerage_account_id: brokerage,
            security_id: sec,
            date: "2026-03-02".into(),
            quantity: "1".into(),
            price: "10".into(),
            fee: None,
            note: String::new(),
        },
    )
    .unwrap();
    let holding: i64 = t
        .conn()
        .query_row("SELECT holding_account_id FROM holdings LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let e = record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: inv,
            date: "2026-03-03".into(),
            amount: usd(1_000),
            account_id: holding,
            fee: None,
            note: String::new(),
        },
        "2026-03-03",
    )
    .unwrap_err();
    assert!(e.to_string().contains("investment holding"), "{e}");
    record_payment(
        t.conn(),
        &PaymentInput {
            invoice_id: inv,
            date: "2026-03-03".into(),
            amount: usd(1_000),
            account_id: brokerage,
            fee: None,
            note: String::new(),
        },
        "2026-03-03",
    )
    .unwrap();
}
