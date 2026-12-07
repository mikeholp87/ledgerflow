#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 4a: loan amortization and the debt payoff planner.
mod common;
use common::*;
use finance_core::Money;
use ledger::loans::{self, *};
use ledger::*;
use proptest::prelude::{prop_assert, prop_assert_eq, prop_assume, proptest};

fn terms(acct: i64, principal: i64, rate: &str, months: u32) -> LoanTerms {
    LoanTerms {
        account_id: acct,
        original_principal: usd(principal),
        annual_rate: dec(rate),
        term_months: months,
        scheduled_payment: None,
        first_payment_date: "2026-02-01".into(),
        extra_monthly: usd(0),
    }
}

fn sums(a: &Amortization) -> (i64, i64, i64) {
    let int: i64 = a.rows.iter().map(|r| r.interest.minor()).sum();
    let prin: i64 = a
        .rows
        .iter()
        .map(|r| r.principal.minor() + r.extra.minor())
        .sum();
    let paid: i64 = a
        .rows
        .iter()
        .map(|r| r.payment.minor() + r.extra.minor())
        .sum();
    (int, prin, paid)
}

#[test]
fn thirty_year_mortgage_matches_the_textbook_numbers() {
    let q = quote(&QuoteRequest {
        principal: usd(20_000_000),
        annual_rate: dec("6"),
        term_months: 360,
        payment: None,
        extra_monthly: None,
        first_payment_date: "2026-02-01".into(),
    })
    .unwrap();
    assert_eq!(
        q.regular_payment.minor(),
        119_910,
        "$1,199.10 is the standard figure for $200k at 6% over 30 years"
    );
    assert_eq!(q.months, 360);
    assert_eq!(
        q.rows[0].interest.minor(),
        100_000,
        "first month: 200,000 x 0.5%"
    );
    assert_eq!(q.rows[0].principal.minor(), 19_910);
    assert_eq!(q.rows.last().unwrap().balance.minor(), 0);
    let (int, prin, paid) = sums(&q);
    assert_eq!(prin, 20_000_000, "principal repaid exactly");
    assert_eq!(int, q.total_interest.minor());
    assert_eq!(paid, 20_000_000 + int);
    assert_eq!(q.total_paid.minor(), paid);
    assert_eq!(q.payoff_date.as_deref(), Some("2056-01-01"));
    // the true-up keeps the last payment within a few cents of the regular one
    assert!(
        (q.rows.last().unwrap().payment.minor() - 119_910).abs() < 200,
        "cents lost to rounding the payment compound to about $1 by the last month"
    );
}

#[test]
fn zero_rate_and_zero_decimal_currency() {
    let q = quote(&QuoteRequest {
        principal: usd(1_200_000),
        annual_rate: dec("0"),
        term_months: 12,
        payment: None,
        extra_monthly: None,
        first_payment_date: "2026-01-31".into(),
    })
    .unwrap();
    assert!(q
        .rows
        .iter()
        .all(|r| r.interest.minor() == 0 && r.payment.minor() == 100_000));
    assert_eq!(q.rows[1].date, "2026-02-28", "month-end clamp");
    assert_eq!(q.rows[2].date, "2026-03-31", "no drift after clamping");
    let jpy = Money::new(cur("JPY"), 1_000_000);
    let q = quote(&QuoteRequest {
        principal: jpy,
        annual_rate: dec("3.5"),
        term_months: 24,
        payment: None,
        extra_monthly: None,
        first_payment_date: "2026-02-01".into(),
    })
    .unwrap();
    assert_eq!(q.rows.last().unwrap().balance.minor(), 0);
    assert_eq!(sums(&q).1, 1_000_000);
}

#[test]
fn extra_payments_save_interest_and_time_and_still_end_at_zero() {
    let base = QuoteRequest {
        principal: usd(10_000_000),
        annual_rate: dec("7"),
        term_months: 120,
        payment: None,
        extra_monthly: None,
        first_payment_date: "2026-02-01".into(),
    };
    let a = quote(&base).unwrap();
    let b = quote(&QuoteRequest {
        extra_monthly: Some(usd(20_000)),
        ..base.clone()
    })
    .unwrap();
    assert!(b.months < a.months);
    assert!(b.total_interest.minor() < a.total_interest.minor());
    assert_eq!(b.rows.last().unwrap().balance.minor(), 0);
    assert_eq!(sums(&b).1, 10_000_000);
    assert!(b.rows.iter().all(|r| r.balance.minor() >= 0));
}

#[test]
fn bad_inputs_are_rejected_not_guessed() {
    let mk = |p: i64, r: &str, n: u32, pay: Option<i64>| {
        quote(&QuoteRequest {
            principal: usd(p),
            annual_rate: dec(r),
            term_months: n,
            payment: pay.map(usd),
            extra_monthly: None,
            first_payment_date: "2026-02-01".into(),
        })
    };
    assert!(mk(0, "5", 12, None).is_err());
    assert!(mk(100_000, "-1", 12, None).is_err());
    assert!(mk(100_000, "101", 12, None).is_err());
    assert!(mk(100_000, "5.12345", 12, None).is_err(), "rate precision");
    assert!(mk(100_000, "5", 0, None).is_err());
    assert!(mk(100_000, "5", 601, None).is_err());
    assert!(
        mk(10_000_000, "12", 12, Some(1000)).is_err(),
        "payment below first month's interest"
    );
    let slow = mk(100_000, "5", 12, Some(500)).unwrap();
    assert!(
        slow.never_paid_off || slow.months > 12,
        "a too-small payment runs past the term, not silently truncated"
    );
}

proptest! {
    #[test]
    fn schedules_always_balance(p in 1_000i64..50_000_000, r in 0u32..2500, n in 1u32..360, extra in 0i64..100_000) {
        let rate = rust_decimal::Decimal::new(i64::from(r), 2);
        let q = quote(&QuoteRequest { principal: usd(p), annual_rate: rate, term_months: n, payment: None, extra_monthly: Some(usd(extra)), first_payment_date: "2026-01-15".into() });
        if let Ok(q) = q {
            prop_assume!(!q.never_paid_off);
            let (int, prin, paid) = sums(&q);
            prop_assert_eq!(prin, p);
            prop_assert_eq!(q.rows.last().unwrap().balance.minor(), 0);
            prop_assert_eq!(paid, p + int);
            prop_assert!(q.rows.windows(2).all(|w| w[1].balance.minor() <= w[0].balance.minor()));
        }
    }
}

#[test]
fn saved_terms_are_validated_and_drive_the_projection() {
    let mut t = setup();
    let chk = t.checking("Checking", 1_000_000);
    let mort = t.account(
        "Mortgage",
        AccountKind::Liability,
        "mortgage",
        "USD",
        Some(20_000_000),
    );
    assert!(
        set_terms(t.conn(), &terms(chk, 100, "5", 12)).is_err(),
        "not a liability"
    );
    let mut bad = terms(mort, 20_000_000, "6", 360);
    bad.original_principal = Money::new(cur("EUR"), 20_000_000);
    assert!(
        set_terms(t.conn(), &bad).is_err(),
        "currency must match the account"
    );
    assert!(get_terms(t.conn(), mort).unwrap().is_none());
    assert!(project(t.conn(), mort, "2026-03-10", None).is_err());
    set_terms(t.conn(), &terms(mort, 20_000_000, "6", 360)).unwrap();
    let rate: String = t
        .conn()
        .query_row(
            "SELECT interest_rate FROM accounts WHERE id = ?1",
            [mort],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rate, "6", "account carries the rate for other features");

    let p = project(t.conn(), mort, "2026-03-10", None).unwrap();
    assert_eq!(
        p.owed.minor(),
        20_000_000,
        "owed comes from the ledger, not from the stored terms"
    );
    assert_eq!(p.regular_payment.minor(), 119_910);
    assert_eq!(
        p.next_payment_date, "2026-04-01",
        "first date on the anchor on or after today"
    );
    assert_eq!(p.baseline.rows[0].date, "2026-04-01");
    assert!(p.with_extra.is_none());
    let e = project(t.conn(), mort, "2026-03-10", Some(usd(50_000))).unwrap();
    assert!(e.interest_saved.unwrap().minor() > 0 && e.months_saved.unwrap() > 0);

    // A real payment changes what is owed; the schedule follows the ledger.
    let split = next_payment_split(t.conn(), mort).unwrap();
    assert_eq!(
        (
            split.payment.minor(),
            split.interest.minor(),
            split.principal.minor()
        ),
        (119_910, 100_000, 19_910)
    );
    tx::record_loan_payment(
        t.conn(),
        &tx::LoanPaymentTx {
            meta: meta("2026-02-01"),
            from_account: chk,
            loan_account: mort,
            principal: split.principal,
            interest: split.interest,
            fees: usd(0),
        },
    )
    .unwrap();
    assert_eq!(
        owed_now(t.conn(), mort).unwrap().minor(),
        20_000_000 - 19_910
    );
    let p2 = project(t.conn(), mort, "2026-03-10", None).unwrap();
    assert!(
        (359..=360).contains(&p2.baseline.months),
        "{}",
        p2.baseline.months
    );
    // a payoff leaves nothing to project
    let sp = next_payment_split(t.conn(), mort).unwrap();
    assert!(sp.interest.minor() > 0);
    delete_terms(t.conn(), mort).unwrap();
    assert!(delete_terms(t.conn(), mort).is_err());
}

fn debt(name: &str, bal: i64, rate: &str, min: i64) -> DebtInput {
    DebtInput {
        name: name.into(),
        account_id: None,
        balance: usd(bal),
        annual_rate: dec(rate),
        min_payment: usd(min),
    }
}

fn req(budget: i64, strategy: loans::Strategy) -> PlanRequest {
    PlanRequest {
        debts: vec![
            debt("Card", 500_000, "24", 10_000),
            debt("Car", 1_000_000, "6", 20_000),
            debt("Store", 50_000, "0", 2_500),
        ],
        monthly_budget: usd(budget),
        strategy,
        start_date: "2026-03-15".into(),
    }
}

#[test]
fn avalanche_beats_snowball_beats_minimums_and_every_cent_is_accounted_for() {
    let c = plan(&req(60_000, loans::Strategy::Avalanche)).unwrap();
    assert!(!c.chosen.never);
    assert!(c.avalanche.total_interest.minor() <= c.snowball.total_interest.minor());
    assert!(c.snowball.total_interest.minor() < c.minimum_only.total_interest.minor());
    assert!(c.chosen.months < c.minimum_only.months);
    for r in [&c.avalanche, &c.snowball, &c.minimum_only] {
        assert_eq!(
            r.total_paid.minor(),
            1_550_000 + r.total_interest.minor(),
            "paid = principal + interest, exactly"
        );
        assert_eq!(r.timeline.last().unwrap().balance_after.minor(), 0);
        assert_eq!(r.payoffs.len(), 3);
        assert!(r
            .timeline
            .iter()
            .all(|m| m.paid.minor() <= 60_000 || std::ptr::eq(r, &c.minimum_only)));
    }
    let store = c
        .avalanche
        .payoffs
        .iter()
        .find(|p| p.name == "Store")
        .unwrap();
    assert!(
        store.month <= 20,
        "the 0% store debt clears on its own minimum"
    );
    assert_eq!(
        c.avalanche.payoffs.first().map(|p| p.name.as_str()),
        Some("Card"),
        "the 24% card is attacked first"
    );
    assert_eq!(c.chosen.timeline[0].date, "2026-04-15");
    // avalanche attacks the 24% card before the 6% car loan
    let card = c
        .avalanche
        .payoffs
        .iter()
        .find(|p| p.name == "Card")
        .unwrap();
    let car = c
        .avalanche
        .payoffs
        .iter()
        .find(|p| p.name == "Car")
        .unwrap();
    assert!(card.month < car.month);
}

#[test]
fn plan_validation_and_hopeless_plans() {
    assert!(
        plan(&req(20_000, loans::Strategy::Avalanche)).is_err(),
        "budget below the minimums"
    );
    let mut mixed = req(60_000, loans::Strategy::Avalanche);
    mixed.debts[0].balance = Money::new(cur("EUR"), 500_000);
    assert!(plan(&mixed).is_err());
    assert!(
        plan(&req(60_000, loans::Strategy::Custom { order: vec![0, 1] })).is_err(),
        "must list every debt"
    );
    assert!(
        plan(&req(
            60_000,
            loans::Strategy::Custom {
                order: vec![0, 0, 1]
            }
        ))
        .is_err(),
        "no repeats"
    );
    assert!(plan(&req(
        60_000,
        loans::Strategy::Custom {
            order: vec![2, 0, 1]
        }
    ))
    .is_ok());
    let empty = PlanRequest {
        debts: vec![],
        monthly_budget: usd(1),
        strategy: loans::Strategy::Avalanche,
        start_date: "2026-01-01".into(),
    };
    assert!(plan(&empty).is_err());
    // minimums below interest: reported as never paid off, not looped forever or faked
    let hopeless = PlanRequest {
        debts: vec![debt("Card", 1_000_000, "30", 1_000)],
        monthly_budget: usd(1_000),
        strategy: loans::Strategy::Avalanche,
        start_date: "2026-01-01".into(),
    };
    let r = plan(&hopeless).unwrap();
    assert!(r.chosen.never && r.chosen.debt_free_date.is_none());
    assert_eq!(r.chosen.months, 1200);
}

#[test]
fn custom_order_is_respected() {
    let c = plan(&req(
        60_000,
        loans::Strategy::Custom {
            order: vec![1, 0, 2],
        },
    ))
    .unwrap();
    let car = c.chosen.payoffs.iter().find(|p| p.name == "Car").unwrap();
    let card = c.chosen.payoffs.iter().find(|p| p.name == "Card").unwrap();
    assert!(car.month <= card.month, "the car loan was put first");
}

#[test]
fn debts_overview_lists_owed_liabilities_with_known_rates() {
    let mut t = setup();
    let _chk = t.checking("Checking", 100);
    let card = t.account(
        "Visa",
        AccountKind::Liability,
        "credit_card",
        "USD",
        Some(300_000),
    );
    let mort = t.account(
        "Mortgage",
        AccountKind::Liability,
        "mortgage",
        "USD",
        Some(20_000_000),
    );
    t.account(
        "Paid off",
        AccountKind::Liability,
        "personal_loan",
        "USD",
        None,
    );
    set_terms(t.conn(), &terms(mort, 20_000_000, "6", 360)).unwrap();
    let d = debts_overview(t.conn()).unwrap();
    assert_eq!(
        d.len(),
        2,
        "zero-balance liabilities and assets are left out"
    );
    let m = d.iter().find(|x| x.account_id == mort).unwrap();
    assert_eq!((m.owed.minor(), m.has_terms), (20_000_000, true));
    assert_eq!(m.min_payment.unwrap().minor(), 119_910);
    let v = d.iter().find(|x| x.account_id == card).unwrap();
    assert!(!v.has_terms && v.min_payment.is_none() && v.annual_rate.is_none());
}
