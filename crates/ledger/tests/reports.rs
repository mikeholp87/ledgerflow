#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;
use common::*;
use finance_core::Money;
use ledger::reports::*;
use ledger::*;

fn req(kind: &str) -> ReportRequest {
    ReportRequest {
        kind: kind.into(),
        from: "2026-01-01".into(),
        to: "2026-03-31".into(),
        filters: Filters::default(),
        budget_id: None,
        period_key: None,
    }
}
fn run_r(t: &mut T, r: &ReportRequest) -> Report {
    run(t.conn(), r, cur("USD")).unwrap()
}
fn money_at(r: &Report, row_label: &str, col: usize) -> Money {
    let row = r
        .rows
        .iter()
        .find(|x| matches!(&x.cells[0], Cell::Text(t) if t == row_label))
        .unwrap_or_else(|| panic!("no row {row_label}"));
    match &row.cells[col] {
        Cell::Money(m) => *m,
        other => panic!("not money: {other:?}"),
    }
}

fn seeded() -> (T, i64, i64) {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let (salary, food, fun, soft) = (
        t.category("Salary"),
        t.category("Food and groceries"),
        t.category("Entertainment"),
        t.category("Software subscriptions"),
    );
    let m = |d: &str, payee: &str, tags: &[&str], biz: bool| {
        let mut x = meta(d);
        x.payee = Some(payee.into());
        x.tags = tags.iter().map(|s| s.to_string()).collect();
        if biz {
            x.classification = Classification::Business;
        }
        x
    };
    tx::record_income(
        t.conn(),
        &single(
            m("2026-01-05", "Acme", &[], false),
            chk,
            salary,
            usd(400_000),
        ),
    )
    .unwrap();
    tx::record_income(
        t.conn(),
        &single(
            m("2026-02-05", "Acme", &[], false),
            chk,
            salary,
            usd(400_000),
        ),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(
            m("2026-01-10", "Market", &["home"], false),
            chk,
            food,
            usd(20_000),
        ),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(
            m("2026-02-10", "Market", &["home"], false),
            card,
            food,
            usd(30_000),
        ),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(
            m("2026-02-12", "StreamFlix", &[], false),
            card,
            fun,
            usd(1_549),
        ),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(
            m("2026-03-02", "CodeHost", &["work"], true),
            chk,
            soft,
            usd(4_000),
        ),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(
            m("2026-03-15", "Market", &[], false),
            chk,
            food,
            usd(10_000),
        ),
    )
    .unwrap();
    tx::record_transfer(
        t.conn(),
        &tx::TransferTx {
            meta: meta("2026-03-20"),
            from_account: chk,
            to_account: card,
            amount: usd(31_549),
        },
    )
    .unwrap();
    (t, chk, card)
}

#[test]
fn report_totals_agree_with_the_ledger_and_dashboard() {
    let (mut t, chk, _) = seeded();
    let flow = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-03-31").unwrap();
    let ie = run_r(&mut t, &req("income_expense"));
    assert_eq!(money_at(&ie, "Total income", 2), flow.income);
    assert_eq!(money_at(&ie, "Total expenses", 2), flow.expenses);
    assert_eq!(
        money_at(&ie, "Net (income − expenses)", 2),
        flow.net_cash_flow,
        "the transfer is not in any total"
    );
    let sc = run_r(&mut t, &req("spending_by_category"));
    assert_eq!(money_at(&sc, "Total", 1), flow.expenses);
    assert_eq!(money_at(&sc, "Food and groceries", 1), usd(60_000));
    let sp = run_r(&mut t, &req("spending_by_payee"));
    assert_eq!(money_at(&sp, "Market", 1), usd(60_000));
    assert_eq!(money_at(&sp, "Total", 1), flow.expenses);
    let cf = run_r(&mut t, &req("cash_flow"));
    assert_eq!(money_at(&cf, "Total", 1), flow.income);
    assert_eq!(money_at(&cf, "2026-02", 2), usd(31_549));
    let ms = run_r(&mut t, &req("monthly_spending"));
    assert_eq!(ms.columns.len(), 1 + 3 + 1);
    assert_eq!(money_at(&ms, "Total", 4), flow.expenses);
    assert_eq!(money_at(&ms, "Food and groceries", 2), usd(30_000));
    let ab = run_r(&mut t, &req("account_balances"));
    let nw = balances::net_worth(t.conn(), cur("USD"), "2026-03-31").unwrap();
    assert_eq!(
        money_at(&ab, "Net worth (assets − liabilities)", 4),
        nw.net_worth
    );
    assert_eq!(
        money_at(&ab, "Card", 3),
        usd(0),
        "card paid off; shown as amount owed"
    );
    let nwr = run_r(&mut t, &req("net_worth"));
    assert_eq!(money_at(&nwr, "2026-03", 1), nw.net_worth);
    assert_eq!(nwr.rows.len(), 3);
    let _ = chk;
}

#[test]
fn filters_narrow_every_report_consistently() {
    let (mut t, chk, card) = seeded();
    let tag = |t: &str| Filters {
        tags: vec![t.into()],
        ..Filters::default()
    };
    let mut r = req("spending_by_category");
    r.filters = tag("home");
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(50_000));
    r.filters = Filters {
        classification: Some("business".into()),
        ..Filters::default()
    };
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(4_000));
    r.filters = Filters {
        accounts: vec![card],
        ..Filters::default()
    };
    assert_eq!(
        money_at(&run_r(&mut t, &r), "Total", 1),
        usd(31_549),
        "entries touching the card (the transfer has no expense)"
    );
    let food = t.category("Food and groceries");
    r.filters = Filters {
        categories: vec![food],
        accounts: vec![chk],
        ..Filters::default()
    };
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(30_000));
    let payee_id = ledger::accounts::list_payees(t.conn())
        .unwrap()
        .into_iter()
        .find(|p| p.name == "StreamFlix")
        .unwrap()
        .id;
    r.filters = Filters {
        payees: vec![payee_id],
        ..Filters::default()
    };
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(1_549));
    // status filter: nothing cleared yet
    r.filters = Filters {
        status: Some(Status::Cleared),
        ..Filters::default()
    };
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(0));
    r.filters = Filters {
        status: Some(Status::Pending),
        ..Filters::default()
    };
    assert_eq!(money_at(&run_r(&mut t, &r), "Total", 1), usd(65_549));
    // date range
    let mut one = req("spending_by_category");
    one.from = "2026-02-01".into();
    one.to = "2026-02-28".into();
    assert_eq!(money_at(&run_r(&mut t, &one), "Total", 1), usd(31_549));
}

#[test]
fn drilldown_rows_add_up_to_the_report_row() {
    let (mut t, _, _) = seeded();
    let r = req("spending_by_category");
    let rep = run_r(&mut t, &r);
    let row = rep
        .rows
        .iter()
        .find(|x| matches!(&x.cells[0], Cell::Text(t) if t == "Food and groceries"))
        .unwrap();
    let rows = drilldown(t.conn(), &r, row.drill.as_ref().unwrap()).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows.iter().map(|d| d.amount.minor()).sum::<i64>(), 60_000);
    assert!(rows
        .iter()
        .all(|d| !d.account.is_empty() && d.category == "Food and groceries"));
    assert_eq!(rows[0].date, "2026-03-15", "newest first");
    // by payee, by month
    let sp = run_r(&mut t, &req("spending_by_payee"));
    let market = sp
        .rows
        .iter()
        .find(|x| matches!(&x.cells[0], Cell::Text(t) if t == "Market"))
        .unwrap();
    assert_eq!(
        drilldown(
            t.conn(),
            &req("spending_by_payee"),
            market.drill.as_ref().unwrap()
        )
        .unwrap()
        .len(),
        3
    );
    let cf = Drill {
        month: Some("2026-02".into()),
        ..Drill::default()
    };
    let d = drilldown(t.conn(), &req("cash_flow"), &cf).unwrap();
    assert_eq!(d.iter().filter(|x| x.category == "Salary").count(), 1);
    assert_eq!(
        drilldown(
            t.conn(),
            &req("spending_by_payee"),
            &Drill {
                payee_id: Some(0),
                ..Drill::default()
            }
        )
        .unwrap()
        .len(),
        0
    );
}

#[test]
fn reports_are_reproducible_and_carry_metadata() {
    let (mut t, _, _) = seeded();
    let a = serde_json::to_value(run_r(&mut t, &req("income_expense"))).unwrap();
    let b = serde_json::to_value(run_r(&mut t, &req("income_expense"))).unwrap();
    let strip = |mut v: serde_json::Value| {
        v["meta"]["generated_at"] = serde_json::Value::Null;
        v
    };
    assert_eq!(strip(a.clone()), strip(b));
    let m = &a["meta"];
    assert_eq!(
        (
            m["reporting_currency"].as_str(),
            m["from"].as_str(),
            m["to"].as_str(),
            m["valuation_date"].as_str()
        ),
        (
            Some("USD"),
            Some("2026-01-01"),
            Some("2026-03-31"),
            Some("2026-03-31")
        )
    );
    assert!(m["basis"].as_str().unwrap().contains("not a statutory"));
    assert!(m["generated_at"].as_str().unwrap().contains('T'));
    // errors
    let mut bad = req("income_expense");
    bad.from = "2026-04-01".into();
    assert!(run(t.conn(), &bad, cur("USD")).is_err());
    assert!(run(t.conn(), &req("nope"), cur("USD")).is_err());
    assert!(
        run(t.conn(), &req("budget_vs_actual"), cur("USD")).is_err(),
        "needs a budget"
    );
}

#[test]
fn missing_rates_are_listed_not_hidden() {
    let (mut t, _, _) = seeded();
    let thb_acct = t.account(
        "Thai",
        AccountKind::Asset,
        "checking",
        "THB",
        Some(1_000_000),
    );
    let travel = t.category("Travel");
    tx::record_expense(
        t.conn(),
        &tx::CategorizedTx {
            meta: meta("2026-03-05"),
            account_id: thb_acct,
            splits: vec![Split {
                category_id: travel,
                amount: thb(350_000),
                memo: String::new(),
            }],
        },
    )
    .unwrap();
    let rep = run_r(&mut t, &req("spending_by_category"));
    assert!(
        rep.meta.missing_data.iter().any(|m| m.contains("THB->USD")),
        "{:?}",
        rep.meta.missing_data
    );
    assert!(
        !rep.rows
            .iter()
            .any(|r| matches!(&r.cells[0], Cell::Text(t) if t == "Travel")),
        "unvalued spending is excluded, not zero-filled"
    );
    rates::set_rate(
        t.conn(),
        cur("USD"),
        cur("THB"),
        dec("35"),
        "2026-03-01",
        "manual",
    )
    .unwrap();
    let rep = run_r(&mut t, &req("spending_by_category"));
    assert!(rep.meta.missing_data.is_empty());
    assert_eq!(money_at(&rep, "Travel", 1), usd(10_000));
}

#[test]
fn budget_vs_actual_uses_the_planner() {
    let (mut t, _, _) = seeded();
    let b = budget::create_budget(
        t.conn(),
        &budget::NewBudget {
            name: "Main".into(),
            method: "category".into(),
            scope: "all".into(),
            period_kind: "monthly".into(),
            custom_start: None,
            custom_end: None,
            currency: cur("USD"),
            rollover_mode: "none".into(),
            start_period: "2026-01".into(),
        },
    )
    .unwrap();
    let food = t.category("Food and groceries");
    budget::set_allocation(
        t.conn(),
        b,
        food,
        "2026-02",
        usd(40_000),
        None,
        "2026-03-31",
    )
    .unwrap();
    let mut r = req("budget_vs_actual");
    r.budget_id = Some(b);
    r.period_key = Some("2026-02".into());
    let rep = run_r(&mut t, &r);
    assert_eq!(rep.meta.budget.as_deref(), Some("Main (category, 2026-02)"));
    assert_eq!(
        (
            money_at(&rep, "Food and groceries", 1),
            money_at(&rep, "Food and groceries", 2),
            money_at(&rep, "Food and groceries", 3)
        ),
        (usd(40_000), usd(30_000), usd(10_000))
    );
}

#[test]
fn csv_neutralises_formula_injection_and_quotes() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let food = t.category("Food and groceries");
    for payee in [
        "=HYPERLINK(\"http://evil\",\"x\")",
        "+cmd|' /C calc'!A0",
        "@SUM(1+1)",
        "Smith, \"Bob\" & Sons",
    ] {
        let mut m = meta("2026-03-01");
        m.payee = Some(payee.into());
        tx::record_expense(t.conn(), &single(m, chk, food, usd(100))).unwrap();
    }
    let rep = run_r(&mut t, &req("spending_by_payee"));
    let csv = to_csv(&rep);
    for line in csv.lines().filter(|l| {
        l.contains("evil") || l.contains("calc") || l.contains("SUM(1") || l.contains("Smith")
    }) {
        assert!(
            !line.starts_with('=') && !line.starts_with('+') && !line.starts_with('@'),
            "{line}"
        );
    }
    assert!(
        csv.contains("'=HYPERLINK"),
        "formula cells are prefixed with an apostrophe"
    );
    assert!(
        csv.contains("\"Smith, \"\"Bob\"\" & Sons\""),
        "commas and quotes are escaped"
    );
    assert!(
        csv.starts_with("Report,Spending by payee\r\n"),
        "metadata first"
    );
    assert!(csv.contains("Reporting currency,USD") && csv.contains("Valuation date,2026-03-31"));
    // numbers stay raw (negative net must not be apostrophe-prefixed)
    let ie = to_csv(&run_r(&mut t, &req("income_expense")));
    assert!(ie.contains("Net (income − expenses),,-4.00"), "{ie}");
}

#[test]
fn html_export_escapes_everything_and_has_no_scripts() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let food = t.category("Food and groceries");
    let mut m = meta("2026-03-01");
    m.payee = Some("<script>alert(1)</script><img src=x onerror=y>".into());
    tx::record_expense(t.conn(), &single(m, chk, food, usd(100))).unwrap();
    let html = to_html(&run_r(&mut t, &req("spending_by_payee")));
    assert!(!html.contains("<script") && !html.contains("<img"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("Content-Security-Policy") && html.contains("Valuation date"));
}

#[test]
fn saved_report_configurations_round_trip() {
    let (mut t, _, _) = seeded();
    let mut r = req("spending_by_category");
    r.filters.tags = vec!["home".into()];
    let id = save_report(t.conn(), "Home spending", &r).unwrap();
    assert_eq!(
        save_report(t.conn(), "home SPENDING", &r).unwrap(),
        id,
        "names are unique case-insensitively (upsert)"
    );
    let list = list_saved(t.conn()).unwrap();
    assert_eq!(
        (list.len(), list[0].request.filters.tags.clone()),
        (1, vec!["home".to_string()])
    );
    assert!(save_report(t.conn(), "", &r).is_err());
    assert!(save_report(t.conn(), "x", &req("nope")).is_err());
    delete_saved(t.conn(), id).unwrap();
    assert!(list_saved(t.conn()).unwrap().is_empty());
}
