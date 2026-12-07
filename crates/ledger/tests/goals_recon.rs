#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;
use common::*;
use ledger::goals::*;
use ledger::reconcile;
use ledger::*;

const TODAY: &str = "2026-01-01";

fn goal(t: &mut T, name: &str, target: i64, deadline: Option<&str>, contrib: i64) -> i64 {
    create_goal(
        t.conn(),
        &NewGoal {
            name: name.into(),
            target: usd(target),
            deadline: deadline.map(Into::into),
            priority: 3,
            monthly_contribution: Some(usd(contrib)),
            notes: String::new(),
        },
    )
    .unwrap()
}

#[test]
fn earmarks_cannot_double_count_money() {
    let mut t = setup();
    let sav = t.account(
        "Savings",
        AccountKind::Asset,
        "savings",
        "USD",
        Some(500_000),
    );
    let (g1, g2) = (
        goal(&mut t, "Emergency", 1_000_000, None, 0),
        goal(&mut t, "Trip", 300_000, None, 0),
    );
    allocate(t.conn(), g1, sav, usd(400_000), TODAY, "start").unwrap();
    let e = allocate(t.conn(), g2, sav, usd(200_000), TODAY, "").unwrap_err();
    assert!(
        e.to_string().contains("1,000.00") || e.to_string().contains("1000.00"),
        "{e}"
    );
    allocate(t.conn(), g2, sav, usd(100_000), TODAY, "").unwrap();
    // an earmark is not a transfer: the ledger balance is untouched
    assert_eq!(t.balance(sav).ledger, usd(500_000));
    let n: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind <> 'opening'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    // raising an existing earmark counts only the increase
    allocate(t.conn(), g1, sav, usd(400_000), TODAY, "same").unwrap();
    assert!(allocate(t.conn(), g1, sav, usd(450_000), TODAY, "").is_err());
    // history records deltas; removing sets to zero
    allocate(t.conn(), g2, sav, usd(0), "2026-02-01", "withdraw").unwrap();
    let ev = events(t.conn(), g2).unwrap();
    assert_eq!(
        (ev[0].delta, ev[0].note.as_str()),
        (usd(-100_000), "withdraw")
    );
    // validation
    let chk = t.checking("Checking", 0);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    assert!(
        allocate(t.conn(), g1, card, usd(1), TODAY, "").is_err(),
        "liabilities cannot hold earmarks"
    );
    assert!(allocate(t.conn(), g1, chk, thb(1), TODAY, "").is_err());
    assert!(allocate(t.conn(), g1, chk, usd(-1), TODAY, "").is_err());
}

#[test]
fn spending_earmarked_money_is_flagged() {
    let mut t = setup();
    let sav = t.account(
        "Savings",
        AccountKind::Asset,
        "savings",
        "USD",
        Some(100_000),
    );
    let g = goal(&mut t, "Car", 500_000, None, 0);
    allocate(t.conn(), g, sav, usd(80_000), TODAY, "").unwrap();
    let shop = t.category("Shopping");
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-10"), sav, shop, usd(50_000)),
    )
    .unwrap();
    let p = progress(t.conn(), g, "2026-01-15").unwrap();
    assert_eq!(p.over_allocated_accounts, vec!["Savings".to_string()]);
}

#[test]
fn progress_math_and_estimates() {
    let mut t = setup();
    let sav = t.account(
        "Savings",
        AccountKind::Asset,
        "savings",
        "USD",
        Some(500_000),
    );
    let g = goal(&mut t, "House", 1_000_000, Some("2026-06-01"), 100_000);
    allocate(t.conn(), g, sav, usd(250_000), TODAY, "").unwrap();
    let p = progress(t.conn(), g, TODAY).unwrap();
    assert_eq!(
        (p.allocated, p.remaining, p.percent_funded),
        (usd(250_000), usd(750_000), dec("25"))
    );
    assert_eq!(p.months_left, Some(5), "151 days / 30.4375 -> 5 months");
    assert_eq!(p.required_monthly, Some(usd(150_000)));
    assert_eq!(p.shortfall_monthly, Some(usd(50_000)));
    assert_eq!(
        p.estimated_completion.as_deref(),
        Some("2026-09-01"),
        "7500/1000 = 8 months"
    );
    assert_eq!(p.on_track, Some(false));
    // with a bigger contribution the goal is on track
    update_goal(
        t.conn(),
        g,
        &GoalPatch {
            name: None,
            target: None,
            deadline: None,
            priority: None,
            monthly_contribution: Some(usd(160_000)),
            notes: None,
            status: None,
        },
    )
    .unwrap();
    let p = progress(t.conn(), g, TODAY).unwrap();
    assert_eq!((p.shortfall_monthly, p.on_track), (None, Some(true)));
    // funded and overdue states
    allocate(t.conn(), g, sav, usd(500_000), TODAY, "").unwrap();
    update_goal(
        t.conn(),
        g,
        &GoalPatch {
            name: None,
            target: Some(usd(500_000)),
            deadline: None,
            priority: None,
            monthly_contribution: None,
            notes: None,
            status: None,
        },
    )
    .unwrap();
    let p = progress(t.conn(), g, TODAY).unwrap();
    assert!(p.funded && p.remaining.is_zero() && p.required_monthly.is_none());
    update_goal(
        t.conn(),
        g,
        &GoalPatch {
            name: None,
            target: Some(usd(900_000)),
            deadline: None,
            priority: None,
            monthly_contribution: None,
            notes: None,
            status: None,
        },
    )
    .unwrap();
    assert!(progress(t.conn(), g, "2026-07-01").unwrap().overdue);
    // validation
    assert!(create_goal(
        t.conn(),
        &NewGoal {
            name: "x".into(),
            target: usd(0),
            deadline: None,
            priority: 3,
            monthly_contribution: None,
            notes: String::new()
        }
    )
    .is_err());
    assert!(create_goal(
        t.conn(),
        &NewGoal {
            name: "x".into(),
            target: usd(5),
            deadline: Some("2026-13-01".into()),
            priority: 3,
            monthly_contribution: None,
            notes: String::new()
        }
    )
    .is_err());
    assert!(create_goal(
        t.conn(),
        &NewGoal {
            name: "x".into(),
            target: usd(5),
            deadline: None,
            priority: 9,
            monthly_contribution: None,
            notes: String::new()
        }
    )
    .is_err());
}

#[test]
fn multi_currency_earmarks_need_rates() {
    let mut t = setup();
    let thb_acct = t.account(
        "Thai savings",
        AccountKind::Asset,
        "savings",
        "THB",
        Some(3_500_000),
    );
    let g = goal(&mut t, "Trip", 100_000, None, 0);
    allocate(t.conn(), g, thb_acct, thb(3_500_000), TODAY, "").unwrap();
    let p = progress(t.conn(), g, TODAY).unwrap();
    assert_eq!(
        (p.allocated, p.missing_rates.clone()),
        (usd(0), vec!["THB->USD".to_string()])
    );
    rates::set_rate(t.conn(), cur("USD"), cur("THB"), dec("35"), TODAY, "manual").unwrap();
    assert_eq!(
        progress(t.conn(), g, TODAY).unwrap().allocated,
        usd(100_000)
    );
}

#[test]
fn projections_compound_and_stop_reporting_at_target() {
    let p = project(usd(120_000), usd(0), usd(10_000), dec("0"), 24).unwrap();
    assert_eq!(p.months_to_target, Some(12));
    assert_eq!(p.points[12].balance, usd(120_000));
    let p = project(usd(120_000), usd(0), usd(10_000), dec("24"), 24).unwrap();
    assert_eq!(p.months_to_target, Some(11), "2% a month compounds");
    assert_eq!(
        project(usd(5), usd(9), usd(0), dec("0"), 3)
            .unwrap()
            .months_to_target,
        Some(0)
    );
    assert!(project(usd(5), usd(1), thb(1), dec("0"), 3).is_err());
    assert!(project(usd(5), usd(1), usd(1), dec("-1"), 3).is_err());
}

// ------------------------------------------------------------ reconciliation

fn rec_setup() -> (T, i64, i64) {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let (salary, food) = (t.category("Salary"), t.category("Food and groceries"));
    tx::record_income(
        t.conn(),
        &single(meta("2026-01-05"), chk, salary, usd(50_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-10"), chk, food, usd(10_000)),
    )
    .unwrap();
    tx::record_expense(t.conn(), &single(meta("2026-01-28"), chk, food, usd(5_000))).unwrap();
    // after the statement date
    tx::record_expense(t.conn(), &single(meta("2026-02-03"), chk, food, usd(7_000))).unwrap();
    (t, chk, food)
}
fn select_all(t: &mut T, rec: i64) {
    let ids: Vec<i64> = reconcile::view(t.conn(), rec)
        .unwrap()
        .candidates
        .iter()
        .map(|c| c.posting_id)
        .collect();
    reconcile::set_selected(t.conn(), rec, &ids, true).unwrap();
}

#[test]
fn reconcile_exact_zero_protects_postings() {
    let (mut t, chk, food) = rec_setup();
    let rec = reconcile::start(t.conn(), chk, "2026-01-31", usd(0), usd(135_000)).unwrap();
    let v = reconcile::view(t.conn(), rec).unwrap();
    assert_eq!(
        v.candidates.len(),
        4,
        "opening + 3 in-range postings; the Feb posting is excluded"
    );
    assert_eq!(v.summary.difference, usd(135_000), "nothing selected yet");
    assert_eq!(v.summary.outstanding_deposits, usd(150_000));
    assert_eq!(v.summary.outstanding_payments, usd(-15_000));
    select_all(&mut t, rec);
    let v = reconcile::view(t.conn(), rec).unwrap();
    assert_eq!(
        (
            v.summary.calculated_balance,
            v.summary.difference,
            v.summary.selected_count
        ),
        (usd(135_000), usd(0), 4)
    );
    assert!(v.summary.opening_matches);
    reconcile::complete(t.conn(), rec, None).unwrap();
    assert_eq!(t.balance(chk).reconciled, usd(135_000));
    assert_eq!(
        t.balance(chk).ledger,
        usd(128_000),
        "later activity is unaffected"
    );
    // protected afterwards, with an explanation
    let id: i64 = t
        .conn()
        .query_row(
            "SELECT entry_id FROM postings WHERE account_id=?1 AND entry_date='2026-01-10'",
            [chk],
            |r| r.get(0),
        )
        .unwrap();
    let err = journal::void_entry(t.conn(), id, "oops").unwrap_err();
    assert!(err.to_string().contains("reconciled statement"), "{err}");
    assert!(journal::set_posting_status(t.conn(), 1, Status::Pending).is_err());
    // second statement must follow the first
    assert!(reconcile::start(t.conn(), chk, "2026-01-15", usd(135_000), usd(0)).is_err());
    let rec2 = reconcile::start(t.conn(), chk, "2026-02-28", usd(135_000), usd(128_000)).unwrap();
    assert!(
        reconcile::start(t.conn(), chk, "2026-03-31", usd(0), usd(0)).is_err(),
        "one open session per account"
    );
    let v2 = reconcile::view(t.conn(), rec2).unwrap();
    assert_eq!((v2.candidates.len(), v2.summary.opening_matches), (1, true));
    let _ = food;
}

#[test]
fn difference_needs_a_visible_documented_adjustment() {
    let (mut t, chk, _) = rec_setup();
    // statement says 1,340.00 but books say 1,350.00: $10 missing
    let rec = reconcile::start(t.conn(), chk, "2026-01-31", usd(0), usd(134_000)).unwrap();
    select_all(&mut t, rec);
    let v = reconcile::view(t.conn(), rec).unwrap();
    assert_eq!(v.summary.difference, usd(-1_000));
    let e = reconcile::complete(t.conn(), rec, None).unwrap_err();
    assert!(e.to_string().contains("differ"), "{e}");
    assert!(reconcile::complete(t.conn(), rec, Some("  ")).is_err());
    assert_eq!(
        t.balance(chk).reconciled,
        usd(0),
        "failed completion changes nothing"
    );
    reconcile::complete(t.conn(), rec, Some("bank fee not yet entered")).unwrap();
    let rows = register::register(
        t.conn(),
        &register::RegisterQuery {
            account_id: chk,
            search: Some("adjustment".into()),
            from: None,
            to: None,
            status: None,
            category_id: None,
            newest_first: true,
            limit: Some(5),
            after: None,
        },
    )
    .unwrap()
    .rows;
    assert_eq!(
        (rows.len(), rows[0].kind, rows[0].amount),
        (1, EntryKind::Adjustment, usd(-1_000)),
        "the adjustment is a normal, visible entry"
    );
    assert!(rows[0].memo.contains("bank fee not yet entered"));
    assert_eq!(t.balance(chk).reconciled, usd(134_000));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn reopen_is_audited_latest_only_and_reverts_protection() {
    let (mut t, chk, _) = rec_setup();
    let r1 = reconcile::start(t.conn(), chk, "2026-01-31", usd(0), usd(135_000)).unwrap();
    select_all(&mut t, r1);
    reconcile::complete(t.conn(), r1, None).unwrap();
    let r2 = reconcile::start(t.conn(), chk, "2026-02-28", usd(135_000), usd(128_000)).unwrap();
    select_all(&mut t, r2);
    reconcile::complete(t.conn(), r2, None).unwrap();
    assert!(
        reconcile::reopen(t.conn(), r1, "typo").is_err(),
        "only the most recent can be reopened"
    );
    assert!(
        reconcile::reopen(t.conn(), r2, "").is_err(),
        "a reason is required"
    );
    reconcile::reopen(t.conn(), r2, "found a duplicate").unwrap();
    assert_eq!(t.balance(chk).reconciled, usd(135_000));
    let id: i64 = t
        .conn()
        .query_row(
            "SELECT entry_id FROM postings WHERE account_id=?1 AND entry_date='2026-02-03'",
            [chk],
            |r| r.get(0),
        )
        .unwrap();
    journal::void_entry(t.conn(), id, "duplicate").unwrap();
    let (n, d): (i64, String) = t
        .conn()
        .query_row(
            "SELECT count(*), max(detail) FROM audit_events WHERE event='reconciliation_reopened'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(n == 1 && d.contains("found a duplicate"), "{d}");
    let h = reconcile::history(t.conn(), chk).unwrap();
    assert_eq!(
        h.iter().map(|r| r.status.as_str()).collect::<Vec<_>>(),
        ["reopened", "completed"]
    );
    assert!(reconcile::reopen(t.conn(), r2, "again").is_err());
}

#[test]
fn credit_cards_use_amount_owed_and_validation() {
    let mut t = setup();
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let shop = t.category("Shopping");
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-05"), card, shop, usd(10_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-12"), card, shop, usd(5_000)),
    )
    .unwrap();
    let rec = reconcile::start(t.conn(), card, "2026-01-31", usd(0), usd(15_000)).unwrap();
    let v = reconcile::view(t.conn(), rec).unwrap();
    assert!(v.reconciliation.liability);
    assert_eq!(
        v.candidates[0].amount,
        usd(10_000),
        "a charge increases what is owed"
    );
    select_all(&mut t, rec);
    assert_eq!(
        reconcile::view(t.conn(), rec).unwrap().summary.difference,
        usd(0)
    );
    reconcile::complete(t.conn(), rec, None).unwrap();
    assert_eq!(
        t.balance(card).reconciled,
        usd(-15_000),
        "ledger keeps credit sign"
    );
    // validation
    let chk = t.checking("Chk", 0);
    assert!(reconcile::start(t.conn(), chk, "2026-01-31", thb(0), thb(0)).is_err());
    assert!(reconcile::start(t.conn(), chk, "nope", usd(0), usd(0)).is_err());
    let income_cat = t.category("Salary");
    assert!(reconcile::start(t.conn(), income_cat, "2026-01-31", usd(0), usd(0)).is_err());
}

#[test]
fn selection_validation_cancel_and_stale_status() {
    let (mut t, chk, _) = rec_setup();
    let other = t.checking("Other", 5_000);
    let rec = reconcile::start(t.conn(), chk, "2026-01-31", usd(0), usd(135_000)).unwrap();
    let foreign: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM postings WHERE account_id=?1",
            [other],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        reconcile::set_selected(t.conn(), rec, &[foreign], true).is_err(),
        "other account's posting"
    );
    let after: i64 = t
        .conn()
        .query_row(
            "SELECT id FROM postings WHERE account_id=?1 AND entry_date='2026-02-03'",
            [chk],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        reconcile::set_selected(t.conn(), rec, &[after], true).is_err(),
        "after the statement date"
    );
    select_all(&mut t, rec);
    reconcile::cancel(t.conn(), rec).unwrap();
    assert_eq!(t.balance(chk).reconciled, usd(0));
    assert!(reconcile::open_session(t.conn(), chk).unwrap().is_none());
    // stale status: activity but never reconciled => needs attention; fresh activity does not
    let st = reconcile::status_by_account(t.conn(), "2026-03-15", 45).unwrap();
    assert!(
        st.iter()
            .find(|s| s.account_id == chk)
            .unwrap()
            .needs_attention
    );
    let st = reconcile::status_by_account(t.conn(), "2026-01-20", 45).unwrap();
    assert!(
        !st.iter()
            .find(|s| s.account_id == chk)
            .unwrap()
            .needs_attention
    );
}
