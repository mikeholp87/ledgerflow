#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 4b: asset valuations and net-worth history.
mod common;
use common::*;
use finance_core::Money;
use ledger::valuation::*;
use ledger::*;

fn house(t: &mut T, value: i64) -> i64 {
    t.account("House", AccountKind::Asset, "property", "USD", Some(value))
}

fn nw(t: &mut T, as_of: &str) -> i64 {
    balances::net_worth(t.conn(), cur("USD"), as_of)
        .unwrap()
        .net_worth
        .minor()
}

#[test]
fn a_valuation_posts_exactly_the_difference_and_is_not_income() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let h = house(&mut t, 30_000_000);
    let before = nw(&mut t, "2026-12-31");
    let flow_before =
        balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();

    let v = record(t.conn(), h, "2026-06-30", usd(32_000_000), "appraisal").unwrap();
    assert_eq!(v.delta.minor(), 2_000_000);
    assert!(v.entry_id.is_some());
    assert_eq!(
        t.balance(h).ledger.minor(),
        32_000_000,
        "the account now shows the valuation"
    );
    assert_eq!(nw(&mut t, "2026-12-31"), before + 2_000_000);
    assert_eq!(
        nw(&mut t, "2026-03-31"),
        before,
        "before the valuation date nothing changed"
    );
    let flow_after =
        balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
    assert_eq!(
        flow_after.income.minor(),
        flow_before.income.minor(),
        "a valuation is not income"
    );
    assert_eq!(flow_after.expenses.minor(), flow_before.expenses.minor());
    assert_eq!(t.balance(chk).ledger.minor(), 1_000_000);

    // the adjustment sits on the dedicated equity account and the ledger still balances
    let eq: i64 = t.conn().query_row("SELECT COALESCE(SUM(amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = 'valuation'", [], |r| r.get(0)).unwrap();
    assert_eq!(eq, -2_000_000);
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());

    // a later, lower valuation is a negative change
    let v2 = record(t.conn(), h, "2026-12-31", usd(31_000_000), "").unwrap();
    assert_eq!(v2.delta.minor(), -1_000_000);
    assert_eq!(nw(&mut t, "2026-12-31"), before + 1_000_000);
    // same value again: recorded, nothing posted
    let v3 = record(t.conn(), h, "2027-01-15", usd(31_000_000), "re-confirmed").unwrap();
    assert!(v3.entry_id.is_none() && v3.delta.minor() == 0);
    assert_eq!(list(t.conn(), h).unwrap().len(), 3);
}

#[test]
fn valuations_are_validated() {
    let mut t = setup();
    let chk = t.checking("Checking", 100);
    let h = house(&mut t, 1_000_000);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    assert!(
        record(t.conn(), chk, "2026-01-01", usd(5), "").is_err(),
        "cash accounts are reconciled, not valued"
    );
    assert!(record(t.conn(), card, "2026-01-01", usd(5), "").is_err());
    assert!(
        record(t.conn(), h, "2026-01-01", Money::new(cur("EUR"), 5), "").is_err(),
        "currency must match"
    );
    assert!(
        record(t.conn(), h, "2026-01-01", usd(-1), "").is_err(),
        "no negative asset values"
    );
    assert!(record(t.conn(), h, "2026-13-01", usd(1), "").is_err());
    record(t.conn(), h, "2026-06-30", usd(1_100_000), "").unwrap();
    let e = record(t.conn(), h, "2026-03-31", usd(900_000), "").unwrap_err();
    assert!(e.to_string().contains("date order"), "{e}");
    record(
        t.conn(),
        h,
        "2026-06-30",
        usd(1_200_000),
        "second on the same day is fine",
    )
    .unwrap();
}

#[test]
fn only_the_latest_valuation_can_be_voided_and_voiding_reverses_the_adjustment() {
    let mut t = setup();
    let h = house(&mut t, 1_000_000);
    let a = record(t.conn(), h, "2026-03-31", usd(1_100_000), "").unwrap();
    let b = record(t.conn(), h, "2026-06-30", usd(1_300_000), "").unwrap();
    assert!(
        void_latest(t.conn(), a.id, "oops").is_err(),
        "not the latest"
    );
    assert!(void_latest(t.conn(), b.id, "  ").is_err(), "needs a reason");
    void_latest(t.conn(), b.id, "typo in value").unwrap();
    assert_eq!(
        t.balance(h).ledger.minor(),
        1_100_000,
        "balance returns to the earlier valuation"
    );
    assert!(void_latest(t.conn(), b.id, "again").is_err());
    let reversals: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind = 'reversal'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reversals, 1, "history is kept, not deleted");
    void_latest(t.conn(), a.id, "no longer needed").unwrap();
    assert_eq!(t.balance(h).ledger.minor(), 1_000_000);
    assert!(list(t.conn(), h).unwrap().iter().all(|v| v.voided));
    // and a valuation can be entered again afterwards
    record(t.conn(), h, "2026-03-31", usd(1_050_000), "").unwrap();
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn assets_overview_lists_non_cash_assets_with_their_latest_valuation() {
    let mut t = setup();
    t.checking("Checking", 100);
    let h = house(&mut t, 1_000_000);
    t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(500_000),
    );
    let before = assets_overview(t.conn()).unwrap();
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|a| a.last_value.is_none()));
    record(t.conn(), h, "2026-06-30", usd(1_200_000), "").unwrap();
    let after = assets_overview(t.conn()).unwrap();
    let r = after.iter().find(|a| a.account_id == h).unwrap();
    assert_eq!(
        (
            r.last_valuation_date.as_deref(),
            r.last_value.map(|v| v.minor())
        ),
        (Some("2026-06-30"), Some(1_200_000))
    );
}

#[test]
fn history_matches_independent_net_worth_and_groups_add_up() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let h = house(&mut t, 20_000_000);
    let food = t.category("Food and groceries");
    t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(500_000),
    );
    let card = t.account(
        "Visa",
        AccountKind::Liability,
        "credit_card",
        "USD",
        Some(200_000),
    );
    tx::record_expense(
        t.conn(),
        &single(meta("2026-02-10"), chk, food, usd(30_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-03-05"), card, food, usd(50_000)),
    )
    .unwrap();
    record(t.conn(), h, "2026-03-31", usd(21_000_000), "").unwrap();
    record(t.conn(), h, "2026-05-31", usd(20_500_000), "").unwrap();

    let hist = net_worth_history(t.conn(), cur("USD"), "2026-06-15", 6).unwrap();
    assert_eq!(hist.points.len(), 6);
    assert_eq!(hist.points[0].month, "2026-01");
    assert_eq!(hist.points[5].month, "2026-06");
    assert!(hist.missing_rates.is_empty());
    for p in &hist.points {
        let (_, month_end) = ledger::dateutil::month_range(&p.month).unwrap();
        let direct = balances::net_worth(t.conn(), cur("USD"), &month_end).unwrap();
        assert_eq!(p.net_worth.minor(), direct.net_worth.minor(), "{}", p.month);
        assert_eq!(p.assets.minor(), direct.assets.minor());
        assert_eq!(p.liabilities_owed.minor(), direct.liabilities_owed.minor());
        let g: Vec<i64> = p.groups.iter().map(|m| m.minor()).collect();
        assert_eq!(g[0] + g[1] + g[2], p.assets.minor());
        assert_eq!(g[3], p.liabilities_owed.minor());
    }
    // the valuation shows up in the right months and in the right group
    let prop = |m: usize| hist.points[m].groups[2].minor();
    assert_eq!(prop(1), 20_000_000);
    assert_eq!(prop(2), 21_000_000);
    assert_eq!(prop(3), 21_000_000);
    assert_eq!(prop(4), 20_500_000);
    assert_eq!(
        hist.points[0].groups[1].minor(),
        500_000,
        "brokerage counts as an investment"
    );
    assert_eq!(
        hist.points[2].liabilities_owed.minor(),
        250_000,
        "card owed rose with March spending"
    );
}

#[test]
fn history_never_invents_exchange_rates() {
    let mut t = setup();
    t.checking("Checking", 100_000);
    t.account(
        "Euro savings",
        AccountKind::Asset,
        "savings",
        "EUR",
        Some(50_000),
    );
    let hist = net_worth_history(t.conn(), cur("USD"), "2026-03-31", 3).unwrap();
    assert_eq!(hist.missing_rates, vec!["EUR->USD".to_string()]);
    assert!(
        hist.points.iter().all(|p| p.net_worth.minor() == 100_000),
        "EUR is left out, not valued at 1:1"
    );
    rates::set_rate(
        t.conn(),
        cur("EUR"),
        cur("USD"),
        dec("1.10"),
        "2026-02-15",
        "manual",
    )
    .unwrap();
    let hist = net_worth_history(t.conn(), cur("USD"), "2026-03-31", 3).unwrap();
    assert_eq!(
        hist.points[2].net_worth.minor(),
        100_000 + 55_000,
        "a rate dated before the month-end is used"
    );
    assert_eq!(
        hist.points[0].net_worth.minor(),
        100_000,
        "January has no rate yet, so EUR is still excluded"
    );
}
