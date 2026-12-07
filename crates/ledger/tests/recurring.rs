#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;
use common::*;
use ledger::dateutil::*;
use ledger::recurring::*;
use ledger::*;
use proptest::prelude::*;
use time::macros::date;

fn sched(account: i64, category: i64, amount: i64, anchor: &str, freq: &str) -> NewSchedule {
    NewSchedule {
        name: "Rent".into(),
        kind: "expense".into(),
        account_id: account,
        to_account_id: None,
        category_id: Some(category),
        payee: "Landlord".into(),
        amount: usd(amount),
        variable: false,
        frequency: freq.into(),
        every_n: 1,
        custom_unit: None,
        anchor_date: anchor.into(),
        end_date: None,
        auto_post: false,
        reminder_days: 3,
        is_subscription: false,
        classification: "personal".into(),
        memo: String::new(),
    }
}
fn dues(t: &mut T, from: &str, to: &str, today: &str) -> Vec<String> {
    occurrences(t.conn(), from, to, today)
        .unwrap()
        .into_iter()
        .map(|o| o.due_date)
        .collect()
}

#[test]
fn scenario_i_month_end_policy_without_duplicates() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let rent = t.category("Housing");
    let id = create_schedule(
        t.conn(),
        &sched(chk, rent, 100_000, "2026-01-31", "monthly"),
    )
    .unwrap();
    let got = dues(&mut t, "2026-01-01", "2026-06-30", "2026-01-31");
    assert_eq!(
        got,
        [
            "2026-01-31",
            "2026-02-28",
            "2026-03-31",
            "2026-04-30",
            "2026-05-31",
            "2026-06-30"
        ]
    );
    // a longer horizon may add later drafts once; after that regenerating creates nothing new
    generate(t.conn(), "2026-01-31", 200).unwrap();
    let before: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM scheduled_occurrences WHERE schedule_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    for _ in 0..3 {
        assert_eq!(generate(t.conn(), "2026-01-31", 200).unwrap().created, 0);
    }
    let after: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM scheduled_occurrences WHERE schedule_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(before, after);
    let dup: i64 = t.conn().query_row("SELECT count(*) FROM (SELECT idempotency_key FROM scheduled_occurrences GROUP BY 1 HAVING count(*) > 1)", [], |r| r.get(0)).unwrap();
    assert_eq!(dup, 0);
    // leap year
    assert_eq!(
        fmt(add_months_clamped(date!(2024 - 01 - 31), 1).unwrap()),
        "2024-02-29"
    );
}

#[test]
fn draft_is_not_a_payment_until_confirmed() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let rent = t.category("Housing");
    let id = create_schedule(
        t.conn(),
        &sched(chk, rent, 100_000, "2026-03-05", "monthly"),
    )
    .unwrap();
    let occ = occurrences(t.conn(), "2026-03-01", "2026-03-31", "2026-03-01").unwrap();
    assert_eq!(occ.len(), 1);
    assert_eq!(occ[0].status, "pending");
    assert_eq!(
        t.balance(chk).ledger,
        usd(500_000),
        "a scheduled bill is not paid"
    );
    let entries: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind='expense'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(entries, 0);
    let eid = confirm(t.conn(), occ[0].id, Some("2026-03-06"), None).unwrap();
    assert_eq!(t.balance(chk).ledger, usd(400_000));
    let d = journal::get_entry(t.conn(), eid).unwrap();
    assert_eq!(
        (d.date.as_str(), d.payee.as_deref()),
        ("2026-03-06", Some("Landlord"))
    );
    assert!(
        d.reference.ends_with(":2026-03-05"),
        "entry links back to its occurrence key: {}",
        d.reference
    );
    assert!(
        confirm(t.conn(), occ[0].id, None, None).is_err(),
        "cannot pay twice"
    );
    assert!(skip(t.conn(), occ[0].id).is_err());
    let after = occurrences(t.conn(), "2026-03-01", "2026-03-31", "2026-03-10").unwrap();
    assert_eq!(
        (after[0].status.as_str(), after[0].entry_id),
        ("posted", Some(eid))
    );
    // regenerating does not recreate the posted occurrence or double-post
    generate(t.conn(), "2026-03-10", 90).unwrap();
    assert_eq!(t.balance(chk).ledger, usd(400_000));
    let _ = id;
}

#[test]
fn variable_bills_overdue_flags_skip_snooze() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let util = t.category("Utilities");
    let mut s = sched(chk, util, 12_000, "2026-03-10", "monthly");
    s.variable = true;
    s.name = "Electric".into();
    create_schedule(t.conn(), &s).unwrap();
    let o = occurrences(t.conn(), "2026-03-01", "2026-05-31", "2026-03-08").unwrap();
    assert!(
        o[0].due_soon && !o[0].overdue,
        "due in 2 days with a 3-day reminder"
    );
    assert!(
        confirm(t.conn(), o[0].id, None, None).is_err(),
        "variable bills need the real amount"
    );
    confirm(t.conn(), o[0].id, None, Some(usd(13_377))).unwrap();
    assert_eq!(t.balance(chk).ledger, usd(500_000 - 13_377));
    // April: not yet paid and now past due
    let o = occurrences(t.conn(), "2026-04-01", "2026-04-30", "2026-04-20").unwrap();
    assert!(o[0].overdue);
    snooze(t.conn(), o[0].id, "2026-04-25").unwrap();
    assert!(!occurrences(t.conn(), "2026-04-01", "2026-04-30", "2026-04-20").unwrap()[0].overdue);
    assert!(
        occurrences(t.conn(), "2026-04-01", "2026-04-30", "2026-04-26").unwrap()[0].overdue,
        "snooze expired"
    );
    skip(t.conn(), o[0].id).unwrap();
    assert_eq!(
        occurrences(t.conn(), "2026-04-01", "2026-04-30", "2026-04-26").unwrap()[0].status,
        "skipped"
    );
    assert_eq!(
        t.balance(chk).ledger,
        usd(500_000 - 13_377),
        "skip pays nothing"
    );
}

#[test]
fn auto_post_is_idempotent_and_only_for_approved_fixed_schedules() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let sav = t.account("Savings", AccountKind::Asset, "savings", "USD", None);
    let rent = t.category("Housing");
    let mut s = sched(chk, rent, 50_000, "2026-03-01", "monthly");
    s.auto_post = true;
    create_schedule(t.conn(), &s).unwrap();
    let mut manual = sched(chk, rent, 7_000, "2026-03-01", "monthly");
    manual.name = "Manual".into();
    create_schedule(t.conn(), &manual).unwrap();
    let mut xfer = sched(chk, rent, 20_000, "2026-03-02", "monthly");
    xfer.name = "Save".into();
    xfer.kind = "transfer".into();
    xfer.category_id = None;
    xfer.to_account_id = Some(sav);
    xfer.auto_post = true;
    create_schedule(t.conn(), &xfer).unwrap();
    let r = generate(t.conn(), "2026-03-15", 30).unwrap();
    assert_eq!(r.auto_posted, 2);
    assert_eq!(
        t.balance(chk).ledger,
        usd(500_000 - 50_000 - 20_000),
        "manual schedule not posted"
    );
    assert_eq!(t.balance(sav).ledger, usd(20_000));
    assert_eq!(generate(t.conn(), "2026-03-15", 30).unwrap().auto_posted, 0);
    assert_eq!(t.balance(chk).ledger, usd(430_000));
    let f = balances::period_flow(t.conn(), cur("USD"), "2026-03-01", "2026-03-31").unwrap();
    assert_eq!(f.expenses, usd(50_000), "the transfer is not an expense");
}

#[test]
fn pause_cancel_resume_keep_history() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let rent = t.category("Housing");
    let id = create_schedule(t.conn(), &sched(chk, rent, 10_000, "2026-03-05", "weekly")).unwrap();
    let o = occurrences(t.conn(), "2026-03-01", "2026-04-30", "2026-03-06").unwrap();
    confirm(t.conn(), o[0].id, None, None).unwrap();
    set_status(t.conn(), id, "paused", "2026-03-06").unwrap();
    let left = occurrences(t.conn(), "2026-03-01", "2026-04-30", "2026-03-06").unwrap();
    assert_eq!(
        left.len(),
        1,
        "only the posted occurrence remains; future drafts removed"
    );
    assert_eq!(left[0].status, "posted");
    set_status(t.conn(), id, "active", "2026-03-06").unwrap();
    assert!(
        occurrences(t.conn(), "2026-03-01", "2026-04-30", "2026-03-06")
            .unwrap()
            .len()
            > 5,
        "resume regenerates"
    );
    set_status(t.conn(), id, "cancelled", "2026-03-06").unwrap();
    assert!(set_status(t.conn(), id, "active", "2026-03-06").is_err());
    assert_eq!(
        t.balance(chk).ledger,
        usd(490_000),
        "posted history untouched"
    );
}

#[test]
fn lookback_is_capped_and_end_dates_respected() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let rent = t.category("Housing");
    let mut s = sched(chk, rent, 10_000, "2025-01-01", "monthly");
    s.end_date = Some("2026-04-01".into());
    create_schedule(t.conn(), &s).unwrap();
    // today = 2026-03-10: lookback starts 2026-01-09, so Feb 1, Mar 1, Apr 1 only
    let all = dues(&mut t, "2020-01-01", "2030-01-01", "2026-03-10");
    assert_eq!(all, ["2026-02-01", "2026-03-01", "2026-04-01"]);
    assert!(create_schedule(t.conn(), &{
        let mut b = sched(chk, rent, 1, "2026-03-05", "monthly");
        b.end_date = Some("2026-01-01".into());
        b
    })
    .is_err());
}

#[test]
fn custom_intervals_and_validation() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let sav = t.account("Savings", AccountKind::Asset, "savings", "USD", None);
    let thb_acct = t.account("Thai", AccountKind::Asset, "checking", "THB", None);
    let (rent, salary) = (t.category("Housing"), t.category("Salary"));
    let mut c = sched(chk, rent, 5_000, "2026-03-01", "custom");
    c.every_n = 10;
    c.custom_unit = Some("day".into());
    create_schedule(t.conn(), &c).unwrap();
    assert_eq!(
        dues(&mut t, "2026-03-01", "2026-03-31", "2026-03-01"),
        ["2026-03-01", "2026-03-11", "2026-03-21", "2026-03-31"]
    );
    let mut q = sched(chk, rent, 5_000, "2026-03-01", "custom");
    q.name = "Q".into();
    q.custom_unit = None;
    assert!(
        create_schedule(t.conn(), &q).is_err(),
        "custom needs a unit"
    );
    let mut bad = sched(chk, salary, 5_000, "2026-03-01", "monthly");
    bad.name = "wrong kind".into();
    assert!(
        create_schedule(t.conn(), &bad).is_err(),
        "expense schedule with an income category"
    );
    let mut tr = sched(chk, rent, 5_000, "2026-03-01", "monthly");
    tr.kind = "transfer".into();
    tr.category_id = None;
    tr.to_account_id = Some(thb_acct);
    assert!(
        create_schedule(t.conn(), &tr).is_err(),
        "cross-currency recurring transfer is not supported"
    );
    tr.to_account_id = Some(sav);
    tr.name = "ok".into();
    create_schedule(t.conn(), &tr).unwrap();
    assert!(create_schedule(t.conn(), &sched(chk, rent, 0, "2026-03-01", "monthly")).is_err());
    assert!(create_schedule(t.conn(), &sched(chk, rent, 1, "2026-02-30", "monthly")).is_err());
}

#[test]
fn subscriptions_costs_price_changes_and_duplicates() {
    let mut t = setup();
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let sw = t.category("Software subscriptions");
    let mk = |t: &mut T, name: &str, payee: &str, minor: i64, freq: &str| {
        let mut s = sched(card, sw, minor, "2026-03-10", freq);
        s.name = name.into();
        s.payee = payee.into();
        s.is_subscription = true;
        create_schedule(t.conn(), &s).unwrap()
    };
    let flix = mk(&mut t, "StreamFlix", "StreamFlix", 1_549, "monthly");
    mk(&mut t, "Cloud", "CloudCo", 12_000, "annual");
    mk(&mut t, "News weekly", "NewsCo", 500, "weekly");
    mk(&mut t, "StreamFlix 4K", "streamflix", 2_000, "monthly");
    let s = subscriptions(t.conn(), cur("USD"), "2026-03-01").unwrap();
    let by = |n: &str| s.rows.iter().find(|r| r.name == n).unwrap();
    assert_eq!(by("StreamFlix").monthly, usd(1_549));
    assert_eq!(by("StreamFlix").annual, usd(18_588));
    assert_eq!(by("Cloud").monthly, usd(1_000));
    assert_eq!(by("Cloud").annual, usd(12_000));
    assert_eq!(
        by("News weekly").annual,
        usd(26_071),
        "5.00 * 365/7 = 260.714.."
    );
    assert_eq!(
        s.monthly_total.minor(),
        1_549 + 1_000 + 2_173 + 2_000,
        "weekly 5.00 -> 21.73/month (half-even)"
    );
    assert_eq!(s.duplicates.len(), 1);
    assert_eq!(
        s.duplicates[0].schedule_ids.len(),
        2,
        "same payee in different case"
    );
    assert_eq!(s.renewals_next_30_days, 4);
    // price increase
    add_price_change(t.conn(), flix, "2026-05-01", usd(1_799)).unwrap();
    let s = subscriptions(t.conn(), cur("USD"), "2026-06-01").unwrap();
    let r = s.rows.iter().find(|r| r.name == "StreamFlix").unwrap();
    assert_eq!(r.amount, usd(1_799));
    assert_eq!(r.latest_increase_pct, Some(dec("16.1")));
    // pending drafts at/after the change use the new price; earlier ones keep the old
    let o = occurrences(t.conn(), "2026-04-01", "2026-06-30", "2026-04-01").unwrap();
    let f: Vec<_> = o
        .iter()
        .filter(|x| x.name == "StreamFlix")
        .map(|x| (x.due_date.clone(), x.amount.minor()))
        .collect();
    assert_eq!(
        f,
        [
            ("2026-04-10".to_string(), 1_549),
            ("2026-05-10".to_string(), 1_799),
            ("2026-06-10".to_string(), 1_799)
        ]
    );
    assert!(add_price_change(t.conn(), flix, "2026-05-01", thb(5)).is_err());
}

#[test]
fn detects_regular_payees_only() {
    let mut t = setup();
    let chk = t.checking("Checking", 5_000_000);
    let (fun, food) = (
        t.category("Entertainment"),
        t.category("Food and groceries"),
    );
    for d in ["2026-01-05", "2026-02-05", "2026-03-06", "2026-04-05"] {
        let mut m = meta(d);
        m.payee = Some("StreamFlix".into());
        tx::record_expense(t.conn(), &single(m, chk, fun, usd(1_549))).unwrap();
    }
    for (i, d) in ["2026-01-03", "2026-01-20", "2026-03-30", "2026-04-02"]
        .iter()
        .enumerate()
    {
        let mut m = meta(d);
        m.payee = Some("Corner Shop".into());
        tx::record_expense(t.conn(), &single(m, chk, food, usd(500 + i as i64 * 700))).unwrap();
    }
    let c = detect(t.conn(), "2026-04-10").unwrap();
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(
        (
            c[0].payee.as_str(),
            c[0].frequency.as_str(),
            c[0].occurrences,
            c[0].variable
        ),
        ("StreamFlix", "monthly", 4, false)
    );
    assert_eq!(
        (c[0].typical_amount, c[0].next_due.as_str()),
        (usd(1_549), "2026-05-05")
    );
    // once a schedule exists for the payee it is no longer suggested
    let mut s = sched(chk, fun, 1_549, "2026-05-05", "monthly");
    s.payee = "streamflix".into();
    create_schedule(t.conn(), &s).unwrap();
    assert!(detect(t.conn(), "2026-04-10").unwrap().is_empty());
}

proptest! {
    #[test]
    fn monthly_dates_never_drift(day in 1u8..=31, month in 1u8..=12, year in 2020i32..2030) {
        let Ok(anchor) = time::Date::from_calendar_date(year, time::Month::try_from(month).unwrap(), day) else { return Ok(()); };
        let ds = due_dates(anchor, Step::Months(1), None, anchor, add_days(anchor, 800).unwrap()).unwrap();
        prop_assert!(ds.windows(2).all(|w| w[0] < w[1]));
        for (k, d) in ds.iter().enumerate() {
            let expect = add_months_clamped(anchor, k as i64).unwrap();
            prop_assert_eq!(*d, expect);
            prop_assert!(d.day() == anchor.day() || d.day() == days_in_month(d.year(), u8::from(d.month())), "{} vs anchor day {}", d, anchor.day());
        }
    }
}
