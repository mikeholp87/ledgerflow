#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;
use common::*;
use finance_core::{Decimal, Money};
use ledger::budget::*;
use ledger::*;
use proptest::prelude::*;

const TODAY: &str = "2026-03-31";

fn budget(t: &mut T, method: &str, rollover: &str) -> i64 {
    create_budget(
        t.conn(),
        &NewBudget {
            name: format!("{method}-{rollover}"),
            method: method.into(),
            scope: "all".into(),
            period_kind: "monthly".into(),
            custom_start: None,
            custom_end: None,
            currency: cur("USD"),
            rollover_mode: rollover.into(),
            start_period: "2026-01".into(),
        },
    )
    .unwrap()
}
fn plan(t: &mut T, b: i64, cat: i64, key: &str, minor: i64) {
    set_allocation(t.conn(), b, cat, key, usd(minor), None, TODAY).unwrap();
}
fn spend(t: &mut T, acct: i64, cat: i64, date: &str, minor: i64) {
    tx::record_expense(t.conn(), &single(meta(date), acct, cat, usd(minor))).unwrap();
}
fn row<'a>(p: &'a Planner, name: &str) -> &'a PlannerRow {
    p.rows
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

#[test]
fn scenario_c_remaining_and_utilization() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let shop = t.category("Shopping");
    let b = budget(&mut t, "category", "none");
    plan(&mut t, b, shop, "2026-03", 50_000);
    spend(&mut t, chk, shop, "2026-03-10", 35_000);
    let p = planner(t.conn(), b, "2026-03", TODAY).unwrap();
    let r = row(&p, "Shopping");
    assert_eq!(
        (r.planned, r.actual, r.remaining),
        (usd(50_000), usd(35_000), usd(15_000))
    );
    assert_eq!(r.pct_used, Some(dec("70")));
    assert_eq!(r.status, "ok");
}

#[test]
fn planner_table_statuses_and_forecast() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let (house, food, soft, travel) = (
        t.category("Housing"),
        t.category("Food and groceries"),
        t.category("Software subscriptions"),
        t.category("Travel"),
    );
    let b = budget(&mut t, "category", "none");
    for (c, planned) in [
        (house, 100_000),
        (food, 50_000),
        (soft, 20_000),
        (travel, 60_000),
    ] {
        plan(&mut t, b, c, "2026-03", planned);
    }
    spend(&mut t, chk, house, "2026-03-01", 85_000);
    spend(&mut t, chk, food, "2026-03-05", 32_000);
    spend(&mut t, chk, soft, "2026-03-06", 17_500);
    spend(&mut t, chk, travel, "2026-03-07", 15_000);
    let other = t.category("Other expenses");
    spend(&mut t, chk, other, "2026-03-08", 1_000);
    // mid-month "today": linear forecast = actual * days / elapsed
    let p = planner(t.conn(), b, "2026-03", "2026-03-10").unwrap();
    assert_eq!(
        row(&p, "Housing").status,
        "warning",
        "85.0% is the warning threshold"
    );
    assert_eq!(row(&p, "Food and groceries").status, "ok");
    assert_eq!(row(&p, "Software subscriptions").status, "warning"); // 87.5%
    assert_eq!(row(&p, "Other expenses").status, "unbudgeted");
    assert_eq!(
        row(&p, "Housing").forecast,
        usd(263_500),
        "85000 * 31 / 10 = 263500"
    );
    assert_eq!(row(&p, "Housing").remaining, usd(15_000));
    let p = planner(t.conn(), b, "2026-03", "2026-04-15").unwrap();
    assert_eq!(
        row(&p, "Housing").forecast,
        usd(85_000),
        "past periods forecast = actual"
    );
    assert_eq!(p.totals.actual_expenses, usd(150_500));
    assert_eq!(p.totals.planned_expenses, usd(230_000));
    // overspend
    spend(&mut t, chk, soft, "2026-03-20", 5_000);
    let p = planner(t.conn(), b, "2026-03", TODAY).unwrap();
    assert_eq!(row(&p, "Software subscriptions").status, "over");
    assert_eq!(row(&p, "Software subscriptions").remaining, usd(-2_500));
}

#[test]
fn rollover_modes() {
    for (mode, expect_apr_carry) in [("none", 0), ("unused", 30_000), ("all", 30_000)] {
        let mut t = setup();
        let chk = t.checking("Checking", 1_000_000);
        let food = t.category("Food and groceries");
        let b = budget(&mut t, "category", mode);
        plan(&mut t, b, food, "2026-01", 50_000);
        plan(&mut t, b, food, "2026-02", 50_000);
        plan(&mut t, b, food, "2026-03", 50_000);
        spend(&mut t, chk, food, "2026-01-10", 20_000); // Jan leftover 30,000
        let p = planner(t.conn(), b, "2026-02", TODAY).unwrap();
        assert_eq!(
            row(&p, "Food and groceries").carried_in,
            usd(expect_apr_carry),
            "mode {mode}"
        );
        assert_eq!(
            row(&p, "Food and groceries").remaining,
            usd(50_000 + expect_apr_carry)
        );
    }
    // overspending: carried only in `all`
    for (mode, carry) in [("none", 0i64), ("unused", 0), ("all", -10_000)] {
        let mut t = setup();
        let chk = t.checking("Checking", 1_000_000);
        let food = t.category("Food and groceries");
        let b = budget(&mut t, "category", mode);
        plan(&mut t, b, food, "2026-01", 50_000);
        spend(&mut t, chk, food, "2026-01-10", 60_000);
        let p = planner(t.conn(), b, "2026-02", TODAY).unwrap();
        let got = p
            .rows
            .iter()
            .find(|r| r.name == "Food and groceries")
            .map(|r| r.carried_in.minor())
            .unwrap_or(0);
        assert_eq!(got, carry, "mode {mode}");
    }
}

#[test]
fn envelope_never_creates_money_and_handles_cards() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000); // $1,000 to budget
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let (food, rent, fun) = (
        t.category("Food and groceries"),
        t.category("Housing"),
        t.category("Entertainment"),
    );
    let b = budget(&mut t, "envelope", "none");
    let unassigned = |t: &mut T| {
        planner(t.conn(), b, "2026-01", TODAY)
            .unwrap()
            .envelope
            .unwrap()
            .unassigned
    };
    assert_eq!(
        unassigned(&mut t),
        usd(100_000),
        "everything starts unassigned"
    );
    plan(&mut t, b, food, "2026-01", 60_000);
    plan(&mut t, b, rent, "2026-01", 40_000);
    assert_eq!(unassigned(&mut t), usd(0));
    // over-assigning is refused and leaves allocations unchanged
    let e = set_allocation(t.conn(), b, fun, "2026-01", usd(1), None, TODAY).unwrap_err();
    assert!(e.to_string().contains("more money than you have"), "{e}");
    let n: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM budget_allocations WHERE category_id=?1",
            [fun],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    // lowering is always allowed and frees money
    plan(&mut t, b, food, "2026-01", 50_000);
    assert_eq!(unassigned(&mut t), usd(10_000));
    // card spending drains the envelope immediately; unassigned unaffected
    spend(&mut t, card, food, "2026-01-05", 8_000);
    let p = planner(t.conn(), b, "2026-01", TODAY).unwrap();
    assert_eq!(row(&p, "Food and groceries").remaining, usd(42_000));
    assert_eq!(p.envelope.as_ref().unwrap().unassigned, usd(10_000));
    // paying the card is a transfer: nothing changes in the envelope view
    tx::record_transfer(
        t.conn(),
        &tx::TransferTx {
            meta: meta("2026-01-20"),
            from_account: chk,
            to_account: card,
            amount: usd(8_000),
        },
    )
    .unwrap();
    let p = planner(t.conn(), b, "2026-01", TODAY).unwrap();
    assert_eq!(p.envelope.as_ref().unwrap().unassigned, usd(10_000));
    // income raises unassigned
    let salary = t.category("Salary");
    tx::record_income(
        t.conn(),
        &single(meta("2026-01-25"), chk, salary, usd(30_000)),
    )
    .unwrap();
    assert_eq!(unassigned(&mut t), usd(40_000));
}

#[test]
fn envelope_overspend_carries_negative_and_leftovers_roll() {
    let mut t = setup();
    let chk = t.checking("Checking", 200_000);
    let (food, fun) = (
        t.category("Food and groceries"),
        t.category("Entertainment"),
    );
    let b = budget(&mut t, "envelope", "none");
    plan(&mut t, b, food, "2026-01", 50_000);
    plan(&mut t, b, fun, "2026-01", 20_000);
    spend(&mut t, chk, food, "2026-01-05", 30_000); // 20,000 left
    spend(&mut t, chk, fun, "2026-01-06", 25_000); // overspent by 5,000
    let jan = planner(t.conn(), b, "2026-01", TODAY).unwrap();
    assert_eq!(jan.envelope.as_ref().unwrap().overspent_envelopes, 1);
    assert_eq!(row(&jan, "Entertainment").remaining, usd(-5_000));
    plan(&mut t, b, food, "2026-02", 10_000);
    let feb = planner(t.conn(), b, "2026-02", TODAY).unwrap();
    assert_eq!(
        row(&feb, "Food and groceries").carried_in,
        usd(20_000),
        "leftover rolls"
    );
    assert_eq!(row(&feb, "Food and groceries").remaining, usd(30_000));
    assert_eq!(
        row(&feb, "Entertainment").carried_in,
        usd(-5_000),
        "overspending stays negative until covered"
    );
    // Σ envelopes + unassigned == budgetable cash, always
    let e = feb.envelope.unwrap();
    assert_eq!(
        e.assigned_total.minor() + e.unassigned.minor(),
        e.budgetable_cash.minor()
    );
}

#[test]
fn zero_based_percentage_and_fifty_thirty_twenty() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let (salary, rent, food, fun, other) = (
        t.category("Salary"),
        t.category("Housing"),
        t.category("Food and groceries"),
        t.category("Entertainment"),
        t.category("Other expenses"),
    );
    tx::record_income(
        t.conn(),
        &single(meta("2026-03-01"), chk, salary, usd(400_000)),
    )
    .unwrap();
    let b = budget(&mut t, "zero_based", "none");
    plan(&mut t, b, salary, "2026-03", 400_000);
    plan(&mut t, b, rent, "2026-03", 150_000);
    plan(&mut t, b, food, "2026-03", 100_000);
    let zb = planner(t.conn(), b, "2026-03", TODAY)
        .unwrap()
        .zero_based
        .unwrap();
    assert_eq!((zb.unallocated, zb.balanced), (usd(150_000), false));
    plan(&mut t, b, fun, "2026-03", 150_000);
    assert!(
        planner(t.conn(), b, "2026-03", TODAY)
            .unwrap()
            .zero_based
            .unwrap()
            .balanced
    );

    // percentage: 30% of income (planned income here = 4000.00)
    update_budget(
        t.conn(),
        b,
        &BudgetPatch {
            name: None,
            method: Some("percentage".into()),
            scope: None,
            rollover_mode: None,
            is_archived: None,
        },
    )
    .unwrap();
    set_allocation(t.conn(), b, rent, "2026-03", usd(0), Some(dec("30")), TODAY).unwrap();
    let p = planner(t.conn(), b, "2026-03", TODAY).unwrap();
    assert_eq!(row(&p, "Housing").planned, usd(120_000));

    // 50/30/20
    update_budget(
        t.conn(),
        b,
        &BudgetPatch {
            name: None,
            method: Some("fifty_thirty_twenty".into()),
            scope: None,
            rollover_mode: None,
            is_archived: None,
        },
    )
    .unwrap();
    set_bucket(t.conn(), rent, Some("needs")).unwrap();
    set_bucket(t.conn(), food, Some("needs")).unwrap();
    set_bucket(t.conn(), fun, Some("wants")).unwrap();
    spend(&mut t, chk, rent, "2026-03-02", 150_000);
    spend(&mut t, chk, food, "2026-03-03", 50_000);
    spend(&mut t, chk, fun, "2026-03-04", 100_000);
    spend(&mut t, chk, other, "2026-03-05", 10_000);
    let p = planner(t.conn(), b, "2026-03", TODAY).unwrap();
    let bk = p.buckets.unwrap();
    assert_eq!(
        (bk[0].bucket.as_str(), bk[0].target, bk[0].actual),
        ("needs", usd(200_000), usd(200_000))
    );
    assert_eq!((bk[1].target, bk[1].actual), (usd(120_000), usd(100_000)));
    assert_eq!(
        (bk[2].target, bk[2].actual),
        (usd(80_000), usd(90_000)),
        "savings = income - needs - wants - unbucketed"
    );
    assert_eq!(p.unbucketed_spending, Some(usd(10_000)));
    assert!(
        set_bucket(t.conn(), salary, Some("needs")).is_err(),
        "income cannot be bucketed"
    );
}

#[test]
fn switching_method_never_touches_the_ledger() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let food = t.category("Food and groceries");
    spend(&mut t, chk, food, "2026-03-03", 5_000);
    let b = budget(&mut t, "category", "none");
    plan(&mut t, b, food, "2026-03", 20_000);
    let snap = |t: &mut T| {
        let n: i64 = t
            .conn()
            .query_row("SELECT count(*) FROM journal_entries", [], |r| r.get(0))
            .unwrap();
        let s: i64 = t
            .conn()
            .query_row(
                "SELECT COALESCE(SUM(amount_minor * id), 0) FROM postings",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (n, s)
    };
    let before = snap(&mut t);
    for m in [
        "zero_based",
        "envelope",
        "percentage",
        "fifty_thirty_twenty",
        "custom",
        "category",
    ] {
        update_budget(
            t.conn(),
            b,
            &BudgetPatch {
                name: None,
                method: Some(m.into()),
                scope: None,
                rollover_mode: None,
                is_archived: None,
            },
        )
        .unwrap();
        planner(t.conn(), b, "2026-03", TODAY).unwrap();
    }
    assert_eq!(snap(&mut t), before);
    assert_eq!(
        row(
            &planner(t.conn(), b, "2026-03", TODAY).unwrap(),
            "Food and groceries"
        )
        .planned,
        usd(20_000),
        "plan data survives"
    );
}

#[test]
fn transfer_copy_suggest_and_validation() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let (food, fun) = (
        t.category("Food and groceries"),
        t.category("Entertainment"),
    );
    for (m, a) in [
        ("2026-01", 30_000),
        ("2026-02", 33_000),
        ("2026-03", 39_000),
    ] {
        spend(&mut t, chk, food, &format!("{m}-10"), a);
    }
    let b = budget(&mut t, "category", "none");
    let s = suggest(t.conn(), b, "2026-04", 3).unwrap();
    assert_eq!(s[0].name, "Food and groceries");
    assert_eq!(
        s[0].suggested,
        usd(34_000),
        "avg 34,000 rounded to whole dollars"
    );
    plan(&mut t, b, food, "2026-04", 40_000);
    transfer_allocation(t.conn(), b, "2026-04", food, fun, usd(15_000)).unwrap();
    let p = planner(t.conn(), b, "2026-04", TODAY).unwrap();
    assert_eq!(
        (
            row(&p, "Food and groceries").planned,
            row(&p, "Entertainment").planned
        ),
        (usd(25_000), usd(15_000))
    );
    assert!(transfer_allocation(t.conn(), b, "2026-04", food, fun, usd(99_000)).is_err());
    assert_eq!(
        copy_period(t.conn(), b, "2026-04", "2026-05", false, TODAY).unwrap(),
        2
    );
    plan(&mut t, b, food, "2026-05", 1);
    assert_eq!(
        copy_period(t.conn(), b, "2026-04", "2026-05", false, TODAY).unwrap(),
        0,
        "no overwrite by default"
    );
    assert_eq!(
        copy_period(t.conn(), b, "2026-04", "2026-05", true, TODAY).unwrap(),
        2
    );
    // validation
    assert!(set_allocation(t.conn(), b, food, "2026-13", usd(1), None, TODAY).is_err());
    assert!(
        set_allocation(t.conn(), b, chk, "2026-04", usd(1), None, TODAY).is_err(),
        "accounts are not categories"
    );
    assert!(set_allocation(t.conn(), b, food, "2026-04", thb(1), None, TODAY).is_err());
    assert!(set_allocation(t.conn(), b, food, "2026-04", usd(-1), None, TODAY).is_err());
    assert!(set_allocation(
        t.conn(),
        b,
        food,
        "2026-04",
        usd(1),
        Some(dec("101")),
        TODAY
    )
    .is_err());
    assert!(
        create_budget(
            t.conn(),
            &NewBudget {
                name: "category-none".into(),
                method: "category".into(),
                scope: "all".into(),
                period_kind: "monthly".into(),
                custom_start: None,
                custom_end: None,
                currency: cur("USD"),
                rollover_mode: "none".into(),
                start_period: "2026-01".into()
            }
        )
        .is_err(),
        "duplicate name"
    );
}

#[test]
fn annual_custom_scope_prior_year_and_missing_rates() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let thb_acct = t.account(
        "Thai",
        AccountKind::Asset,
        "checking",
        "THB",
        Some(10_000_000),
    );
    let (food, travel) = (t.category("Food and groceries"), t.category("Travel"));
    spend(&mut t, chk, food, "2025-03-10", 10_000);
    spend(&mut t, chk, food, "2026-03-10", 12_000);
    let mut biz = meta("2026-03-12");
    biz.classification = Classification::Business;
    tx::record_expense(t.conn(), &single(biz, chk, food, usd(7_000))).unwrap();
    // scope filter
    let mk =
        |t: &mut T, name: &str, scope: &str, kind: &str, cs: Option<&str>, ce: Option<&str>| {
            create_budget(
                t.conn(),
                &NewBudget {
                    name: name.into(),
                    method: "category".into(),
                    scope: scope.into(),
                    period_kind: kind.into(),
                    custom_start: cs.map(Into::into),
                    custom_end: ce.map(Into::into),
                    currency: cur("USD"),
                    rollover_mode: "none".into(),
                    start_period: "2025-01".into(),
                },
            )
            .unwrap()
        };
    let (all, personal, bizb) = (
        mk(&mut t, "all", "all", "monthly", None, None),
        mk(&mut t, "personal", "personal", "monthly", None, None),
        mk(&mut t, "biz", "business", "monthly", None, None),
    );
    plan(&mut t, all, food, "2026-03", 1);
    for (b, expect) in [(all, 19_000), (personal, 12_000), (bizb, 7_000)] {
        set_allocation(t.conn(), b, food, "2026-03", usd(1), None, TODAY).unwrap();
        let p = planner(t.conn(), b, "2026-03", TODAY).unwrap();
        assert_eq!(row(&p, "Food and groceries").actual, usd(expect));
    }
    // prior-year comparison
    let p = planner(t.conn(), all, "2026-03", TODAY).unwrap();
    assert_eq!(
        row(&p, "Food and groceries").prior_year_actual,
        Some(usd(10_000))
    );
    // annual
    let ann = mk(&mut t, "annual", "all", "annual", None, None);
    set_allocation(t.conn(), ann, food, "2026", usd(100_000), None, TODAY).unwrap();
    assert_eq!(
        row(
            &planner(t.conn(), ann, "2026", TODAY).unwrap(),
            "Food and groceries"
        )
        .actual,
        usd(19_000)
    );
    assert!(planner(t.conn(), ann, "2026-03", TODAY).is_err());
    // custom period
    let cust = mk(
        &mut t,
        "trip",
        "all",
        "custom",
        Some("2026-03-01"),
        Some("2026-03-11"),
    );
    set_allocation(t.conn(), cust, food, "custom", usd(50_000), None, TODAY).unwrap();
    assert_eq!(
        row(
            &planner(t.conn(), cust, "custom", TODAY).unwrap(),
            "Food and groceries"
        )
        .actual,
        usd(12_000),
        "only through 03-11"
    );
    assert!(create_budget(
        t.conn(),
        &NewBudget {
            name: "bad".into(),
            method: "custom".into(),
            scope: "all".into(),
            period_kind: "custom".into(),
            custom_start: Some("2026-05-01".into()),
            custom_end: Some("2026-04-01".into()),
            currency: cur("USD"),
            rollover_mode: "none".into(),
            start_period: "2026-01".into()
        }
    )
    .is_err());
    // foreign-currency spending without a rate is flagged, not guessed
    tx::record_expense(
        t.conn(),
        &tx::CategorizedTx {
            meta: meta("2026-03-15"),
            account_id: thb_acct,
            splits: vec![Split {
                category_id: travel,
                amount: thb(350_000),
                memo: String::new(),
            }],
        },
    )
    .unwrap();
    plan(&mut t, all, travel, "2026-03", 1);
    let p = planner(t.conn(), all, "2026-03", TODAY).unwrap();
    assert_eq!(p.missing_rates, vec!["THB->USD".to_string()]);
    assert_eq!(row(&p, "Travel").actual, usd(0));
    rates::set_rate(
        t.conn(),
        cur("USD"),
        cur("THB"),
        dec("35"),
        "2026-03-01",
        "manual",
    )
    .unwrap();
    let p = planner(t.conn(), all, "2026-03", TODAY).unwrap();
    assert!(p.missing_rates.is_empty());
    assert_eq!(row(&p, "Travel").actual, usd(10_000), "3500.00 THB / 35");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, ..ProptestConfig::default() })]

    /// Whatever sequence of assignments is attempted, accepted ones never leave unassigned < 0,
    /// and rejected ones leave the plan unchanged.
    #[test]
    fn envelope_allocations_cannot_create_money(ops in prop::collection::vec((0usize..4, 0i64..400_000), 1..25)) {
        let mut t = setup();
        let chk = t.checking("Checking", 500_000);
        let cats = [t.category("Housing"), t.category("Food and groceries"), t.category("Travel"), t.category("Entertainment")];
        let b = budget(&mut t, "envelope", "none");
        for (i, amt) in ops {
            let before: Vec<(i64, i64)> = {
                let mut s = t.conn().prepare("SELECT category_id, planned_minor FROM budget_allocations ORDER BY category_id").unwrap();
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|x| x.unwrap()).collect()
            };
            let res = set_allocation(t.conn(), b, cats[i], "2026-01", usd(amt), None, TODAY);
            let after: Vec<(i64, i64)> = {
                let mut s = t.conn().prepare("SELECT category_id, planned_minor FROM budget_allocations ORDER BY category_id").unwrap();
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|x| x.unwrap()).collect()
            };
            if res.is_err() { prop_assert_eq!(before, after); }
            let e = planner(t.conn(), b, "2026-01", TODAY).unwrap().envelope.unwrap();
            prop_assert!(e.unassigned.minor() >= 0);
            prop_assert_eq!(e.assigned_total.minor() + e.unassigned.minor(), e.budgetable_cash.minor());
            prop_assert!(e.assigned_total.minor() <= 500_000);
        }
        let _ = (chk, Money::zero(cur("USD")), Decimal::ZERO);
    }
}
