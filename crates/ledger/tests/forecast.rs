#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 4c: cash-flow forecast.
mod common;
use common::*;
use finance_core::Money;
use ledger::forecast::*;
use ledger::recurring::{create_schedule, NewSchedule};
use ledger::*;

#[allow(clippy::too_many_arguments)]
fn sched(
    t: &mut T,
    name: &str,
    kind: &str,
    from: i64,
    to: Option<i64>,
    cat: Option<i64>,
    amount: Money,
    anchor: &str,
) -> i64 {
    create_schedule(
        t.conn(),
        &NewSchedule {
            name: name.into(),
            kind: kind.into(),
            account_id: from,
            to_account_id: to,
            category_id: cat,
            payee: String::new(),
            amount,
            variable: false,
            frequency: "monthly".into(),
            every_n: 1,
            custom_unit: None,
            anchor_date: anchor.into(),
            end_date: None,
            auto_post: false,
            reminder_days: 3,
            is_subscription: false,
            classification: "personal".into(),
            memo: String::new(),
        },
    )
    .unwrap()
}

fn req(horizon: u32, baseline: Baseline) -> ForecastRequest {
    ForecastRequest {
        today: "2026-03-15".into(),
        horizon_days: horizon,
        currency: cur("USD"),
        accounts: vec![],
        baseline,
        minimum_balance: None,
        one_offs: vec![],
        include_loans: true,
    }
}

fn sum_events(f: &Forecast) -> i64 {
    f.events.iter().map(|e| e.amount.minor()).sum()
}

#[test]
fn schedules_project_exactly_and_the_series_is_consistent() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let housing = t.category("Housing");
    let salary = t.category("Salary");
    sched(
        &mut t,
        "Payroll",
        "income",
        chk,
        None,
        Some(salary),
        usd(500_000),
        "2026-04-01",
    );
    sched(
        &mut t,
        "Rent",
        "expense",
        chk,
        None,
        Some(housing),
        usd(145_000),
        "2026-04-03",
    );

    let f = forecast(t.conn(), &req(90, Baseline::None)).unwrap();
    assert_eq!(
        (f.start_date.as_str(), f.end_date.as_str()),
        ("2026-03-15", "2026-06-13")
    );
    assert_eq!(f.events.len(), 6, "3 paydays and 3 rents in 90 days");
    assert_eq!(f.starting_balance.minor(), 100_000);
    assert_eq!(
        f.ending_balance.minor(),
        100_000 + 3 * 500_000 - 3 * 145_000
    );
    assert_eq!(
        f.ending_balance.minor(),
        f.starting_balance.minor() + sum_events(&f),
        "ending = start + events (no baseline)"
    );
    assert_eq!(f.days.len(), 91);
    assert_eq!(f.days[0].date, "2026-03-15");
    assert!(f.days.windows(2).all(|w| w[0].date < w[1].date));
    assert!(f
        .days
        .iter()
        .all(|d| d.balance.minor() >= f.lowest.balance.minor()));
    assert_eq!(f.lowest.date, "2026-03-15", "balance only rises from here");
    assert_eq!(f.total_in.minor(), 1_500_000);
    assert_eq!(f.total_out.minor(), 435_000);
    assert_eq!(f.months.len(), 4, "March to June");
    assert_eq!(
        f.months.last().unwrap().ending_balance.minor(),
        f.ending_balance.minor()
    );
    assert!(f.first_below_minimum.is_none());
    // day-by-day: payday on 04-01 lifts the balance by exactly the salary
    let on = |d: &str| f.days.iter().find(|x| x.date == d).unwrap().balance.minor();
    assert_eq!(on("2026-04-01") - on("2026-03-31"), 500_000);
    assert_eq!(on("2026-04-03") - on("2026-04-02"), -145_000);
}

#[test]
fn already_posted_bills_are_not_counted_twice() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let housing = t.category("Housing");
    let rent = sched(
        &mut t,
        "Rent",
        "expense",
        chk,
        None,
        Some(housing),
        usd(145_000),
        "2026-04-03",
    );
    // the April rent was already recorded with its future date and linked to its occurrence
    let entry = tx::record_expense(
        t.conn(),
        &single(meta("2026-04-03"), chk, housing, usd(145_000)),
    )
    .unwrap();
    t.conn()
        .execute(
            "INSERT INTO scheduled_occurrences (schedule_id, due_date, idempotency_key, status, amount_minor, entry_id, created_at)
             VALUES (?1, '2026-04-03', 'k1', 'posted', 145000, ?2, '2026-03-01T00:00:00Z')",
            (rent, entry),
        )
        .unwrap();
    let f = forecast(t.conn(), &req(60, Baseline::None)).unwrap();
    let rents: Vec<&Event> = f.events.iter().filter(|e| e.date == "2026-04-03").collect();
    assert_eq!(rents.len(), 1, "once, not twice");
    assert_eq!(rents[0].source, "recorded");
    assert_eq!(
        f.starting_balance.minor(),
        1_000_000,
        "a future-dated entry is not in today's balance"
    );
    // May and June rents still come from the schedule
    assert_eq!(
        f.events.iter().filter(|e| e.source == "schedule").count(),
        1,
        "only May 3; June 3 is beyond 60 days"
    );
    assert_eq!(f.ending_balance.minor(), 1_000_000 - 2 * 145_000);
}

#[test]
fn overdue_bills_land_on_the_first_day_and_skipped_ones_vanish() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let housing = t.category("Housing");
    let rent = sched(
        &mut t,
        "Rent",
        "expense",
        chk,
        None,
        Some(housing),
        usd(145_000),
        "2026-03-01",
    );
    t.conn()
        .execute(
            "INSERT INTO scheduled_occurrences (schedule_id, due_date, idempotency_key, status, amount_minor, created_at)
             VALUES (?1, '2026-03-01', 'k0', 'pending', 145000, '2026-03-01T00:00:00Z')",
            [rent],
        )
        .unwrap();
    let f = forecast(t.conn(), &req(30, Baseline::None)).unwrap();
    let o = f.events.iter().find(|e| e.source == "overdue").unwrap();
    assert_eq!(
        (o.date.as_str(), o.amount.minor()),
        ("2026-03-16", -145_000)
    );
    assert!(o.label.contains("overdue"));
    // the April rent is a normal scheduled event (outside 30 days: 04-01 > 04-14? within): count both
    assert_eq!(
        f.events.iter().filter(|e| e.source == "schedule").count(),
        1
    );
    t.conn()
        .execute(
            "UPDATE scheduled_occurrences SET status = 'skipped' WHERE idempotency_key = 'k0'",
            [],
        )
        .unwrap();
    let f = forecast(t.conn(), &req(30, Baseline::None)).unwrap();
    assert!(f.events.iter().all(|e| e.source != "overdue"));
}

#[test]
fn transfers_between_cash_accounts_net_to_zero_but_card_payments_cost_cash() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let sav = t.account(
        "Savings",
        AccountKind::Asset,
        "savings",
        "USD",
        Some(100_000),
    );
    let card = t.account(
        "Visa",
        AccountKind::Liability,
        "credit_card",
        "USD",
        Some(80_000),
    );
    sched(
        &mut t,
        "Save",
        "transfer",
        chk,
        Some(sav),
        None,
        usd(50_000),
        "2026-04-01",
    );
    sched(
        &mut t,
        "Pay card",
        "transfer",
        chk,
        Some(card),
        None,
        usd(80_000),
        "2026-04-05",
    );
    let f = forecast(t.conn(), &req(30, Baseline::None)).unwrap();
    assert_eq!(
        f.starting_balance.minor(),
        600_000,
        "both cash accounts are included"
    );
    assert!(
        f.events.iter().all(|e| e.label != "Save"),
        "money moving between your own cash accounts changes nothing"
    );
    assert_eq!(f.events.len(), 1);
    assert_eq!(f.ending_balance.minor(), 520_000);
    // only the checking account selected: the savings transfer is now an outflow
    let mut r = req(30, Baseline::None);
    r.accounts = vec![chk];
    let f = forecast(t.conn(), &r).unwrap();
    assert_eq!(f.starting_balance.minor(), 500_000);
    assert_eq!(f.ending_balance.minor(), 500_000 - 50_000 - 80_000);
}

#[test]
fn baseline_average_is_exact_and_leaves_out_what_schedules_already_cover() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let food = t.category("Food and groceries");
    let housing = t.category("Housing");
    // lookback for 2026-03-15 and 3 months = 2025-12-01 ..= 2026-02-28 (90 days)
    tx::record_expense(
        t.conn(),
        &single(meta("2025-12-10"), chk, food, usd(30_001)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-10"), chk, food, usd(30_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-02-10"), chk, food, usd(40_000)),
    )
    .unwrap();
    // rent is covered by a schedule (category) and must not be double counted
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-03"), chk, housing, usd(145_000)),
    )
    .unwrap();
    // a bill that came from a scheduled occurrence is excluded too
    let other = t.category("Utilities");
    let bill = tx::record_expense(
        t.conn(),
        &single(meta("2026-02-02"), chk, other, usd(7_777)),
    )
    .unwrap();
    let s = sched(
        &mut t,
        "Rent",
        "expense",
        chk,
        None,
        Some(housing),
        usd(145_000),
        "2026-04-03",
    );
    t.conn()
        .execute(
            "INSERT INTO scheduled_occurrences (schedule_id, due_date, idempotency_key, status, amount_minor, entry_id, created_at)
             VALUES (?1, '2026-02-02', 'old', 'posted', 7777, ?2, '2026-02-01T00:00:00Z')",
            (s, bill),
        )
        .unwrap();
    // spending outside the 3 months is ignored
    tx::record_expense(
        t.conn(),
        &single(meta("2025-11-30"), chk, food, usd(99_999)),
    )
    .unwrap();

    let f = forecast(t.conn(), &req(90, Baseline::Average { lookback_months: 3 })).unwrap();
    // 100,001 over 90 days, horizon 90 days => the allowance sums to exactly 100,001
    assert_eq!(f.baseline_total.minor(), 100_001);
    assert_eq!(f.baseline_monthly.minor(), 33_333);
    assert_eq!(
        f.starting_balance.minor(),
        1_000_000 - 352_777,
        "history already reduced today's balance"
    );
    assert_eq!(
        f.ending_balance.minor(),
        f.starting_balance.minor() - 3 * 145_000 - 100_001
    );
    // short horizons use the exact cumulative share, never a rounded daily figure that drifts
    let f7 = forecast(t.conn(), &req(7, Baseline::Average { lookback_months: 3 })).unwrap();
    assert_eq!(f7.baseline_total.minor(), 100_001 * 7 / 90);
}

#[test]
fn fixed_baseline_spreads_a_monthly_amount_exactly() {
    let mut t = setup();
    t.checking("Checking", 1_000_000);
    let f = forecast(
        t.conn(),
        &req(
            365,
            Baseline::Fixed {
                monthly: usd(30_000),
            },
        ),
    )
    .unwrap();
    assert_eq!(f.baseline_total.minor(), 360_000, "12 x 30,000 over a year");
    let f = forecast(
        t.conn(),
        &req(
            30,
            Baseline::Fixed {
                monthly: usd(30_000),
            },
        ),
    )
    .unwrap();
    assert_eq!(f.baseline_total.minor(), 360_000 * 30 / 365);
    assert!(forecast(t.conn(), &req(30, Baseline::Fixed { monthly: usd(-1) })).is_err());
    let none = forecast(t.conn(), &req(30, Baseline::Average { lookback_months: 3 })).unwrap();
    assert_eq!(none.baseline_total.minor(), 0);
    assert!(
        none.warnings
            .iter()
            .any(|w| w.contains("no everyday spending history")),
        "{:?}",
        none.warnings
    );
}

#[test]
fn loan_payments_are_included_unless_a_schedule_already_pays_them() {
    let mut t = setup();
    let chk = t.checking("Checking", 5_000_000);
    let car = t.account(
        "Car loan",
        AccountKind::Liability,
        "vehicle_loan",
        "USD",
        Some(1_200_000),
    );
    loans::set_terms(
        t.conn(),
        &loans::LoanTerms {
            account_id: car,
            original_principal: usd(1_200_000),
            annual_rate: dec("0"),
            term_months: 12,
            scheduled_payment: None,
            first_payment_date: "2026-04-01".into(),
            extra_monthly: usd(0),
        },
    )
    .unwrap();
    let f = forecast(t.conn(), &req(80, Baseline::None)).unwrap();
    let pays: Vec<&Event> = f.events.iter().filter(|e| e.source == "loan").collect();
    assert_eq!(pays.len(), 3, "April 1, May 1, June 1");
    assert!(pays
        .iter()
        .all(|e| e.amount.minor() == -100_000 && e.estimated));
    let mut r = req(80, Baseline::None);
    r.include_loans = false;
    assert!(forecast(t.conn(), &r).unwrap().events.is_empty());
    sched(
        &mut t,
        "Car payment",
        "transfer",
        chk,
        Some(car),
        None,
        usd(100_000),
        "2026-04-01",
    );
    let f = forecast(t.conn(), &req(80, Baseline::None)).unwrap();
    assert!(
        f.events.iter().all(|e| e.source != "loan"),
        "the scheduled transfer already pays this loan"
    );
    assert_eq!(f.events.len(), 3);
}

#[test]
fn one_offs_and_the_minimum_balance_warning() {
    let mut t = setup();
    t.checking("Checking", 1_000_000);
    let mut r = req(60, Baseline::None);
    r.one_offs = vec![OneOff {
        date: "2026-04-20".into(),
        label: "New laptop".into(),
        amount: usd(-1_200_000),
    }];
    r.minimum_balance = Some(usd(100_000));
    let f = forecast(t.conn(), &r).unwrap();
    assert_eq!(f.lowest.date, "2026-04-20");
    assert_eq!(f.lowest.balance.minor(), -200_000);
    let b = f.first_below_minimum.unwrap();
    assert_eq!(
        (b.date.as_str(), b.balance.minor()),
        ("2026-04-20", -200_000)
    );
    // already below the minimum today
    let mut r = req(10, Baseline::None);
    r.minimum_balance = Some(usd(2_000_000));
    assert_eq!(
        forecast(t.conn(), &r)
            .unwrap()
            .first_below_minimum
            .unwrap()
            .date,
        "2026-03-15"
    );
    // validation
    for bad in [
        OneOff {
            date: "2026-03-15".into(),
            label: "today".into(),
            amount: usd(-1),
        },
        OneOff {
            date: "2027-01-01".into(),
            label: "too far".into(),
            amount: usd(-1),
        },
        OneOff {
            date: "2026-04-01".into(),
            label: "".into(),
            amount: usd(-1),
        },
        OneOff {
            date: "2026-04-01".into(),
            label: "zero".into(),
            amount: usd(0),
        },
        OneOff {
            date: "2026-04-01".into(),
            label: "euro".into(),
            amount: Money::new(cur("EUR"), -1),
        },
    ] {
        let mut r = req(60, Baseline::None);
        r.one_offs = vec![bad];
        assert!(forecast(t.conn(), &r).is_err());
    }
}

#[test]
fn inputs_are_validated() {
    let mut t = setup();
    let chk = t.checking("Checking", 100);
    let house = t.account("House", AccountKind::Asset, "property", "USD", Some(100));
    assert!(forecast(t.conn(), &req(0, Baseline::None)).is_err());
    assert!(forecast(t.conn(), &req(731, Baseline::None)).is_err());
    let mut r = req(30, Baseline::None);
    r.accounts = vec![house];
    assert!(
        forecast(t.conn(), &r).is_err(),
        "property is not a cash account"
    );
    r.accounts = vec![chk];
    assert!(forecast(t.conn(), &r).is_ok());
    let mut r = req(30, Baseline::None);
    r.currency = cur("THB");
    assert!(
        forecast(t.conn(), &r).is_err(),
        "no cash account in that currency"
    );
    let mut r = req(30, Baseline::None);
    r.today = "2026-02-30".into();
    assert!(forecast(t.conn(), &r).is_err());
    // a schedule in another currency is left out with a visible warning, not converted
    let eur = t.account("Euro", AccountKind::Asset, "checking", "EUR", Some(1000));
    let hs = t.category("Housing");
    sched(
        &mut t,
        "Euro rent",
        "expense",
        eur,
        None,
        Some(hs),
        Money::new(cur("EUR"), 500),
        "2026-04-01",
    );
    let f = forecast(t.conn(), &req(60, Baseline::None)).unwrap();
    assert!(f.events.is_empty());
    assert!(
        f.warnings.iter().any(|w| w.contains("another currency")),
        "{:?}",
        f.warnings
    );
}
