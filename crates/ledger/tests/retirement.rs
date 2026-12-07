#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 4e: retirement scenarios.
mod common;
use common::*;
use finance_core::Money;
use ledger::retirement::*;
use ledger::*;
use proptest::prelude::{prop_assert, proptest, ProptestConfig};

/// Everything zero; tests change only what they need.
fn base() -> Scenario {
    Scenario {
        current_age: 60,
        retirement_age: 65,
        plan_to_age: 85,
        current_savings: usd(0),
        annual_contribution: usd(0),
        contribution_growth_pct: dec("0"),
        return_before_pct: dec("0"),
        return_after_pct: dec("0"),
        inflation_pct: dec("0"),
        spending_today: usd(0),
        other_income_today: usd(0),
        other_income_start_age: 67,
    }
}

fn check_identities(p: &Projection) {
    for r in &p.rows {
        assert_eq!(
            r.end_balance.minor(),
            r.start_balance.minor() + r.growth.minor() + r.contribution.minor()
                - r.withdrawal.minor(),
            "age {}: every row adds up",
            r.age
        );
        assert!(r.end_balance.minor() >= 0, "balances never go negative");
        assert!(r.withdrawal.minor() <= r.need.minor());
    }
    for w in p.rows.windows(2) {
        assert_eq!(
            w[0].end_balance.minor(),
            w[1].start_balance.minor(),
            "years chain together"
        );
    }
}

#[test]
fn savings_run_out_at_the_hand_computed_age() {
    // $100,000, $10,000 a year from 65, no growth, no inflation: ten years of money.
    let s = Scenario {
        current_savings: usd(10_000_000),
        spending_today: usd(1_000_000),
        ..base()
    };
    let p = project(&s).unwrap();
    assert_eq!(p.rows.len(), 26, "ages 60 through 85");
    assert_eq!(p.balance_at_retirement.minor(), 10_000_000);
    assert_eq!(
        p.depleted_age,
        Some(75),
        "ages 65-74 are paid in full; 75 cannot be"
    );
    assert!(!p.success);
    assert_eq!(
        p.rows
            .iter()
            .find(|r| r.age == 74)
            .unwrap()
            .end_balance
            .minor(),
        0
    );
    let r75 = p.rows.iter().find(|r| r.age == 75).unwrap();
    assert_eq!(
        (r75.need.minor(), r75.withdrawal.minor()),
        (1_000_000, 0),
        "the unmet need is shown, not hidden"
    );
    assert_eq!(p.first_year_need.minor(), 1_000_000);
    check_identities(&p);
}

#[test]
fn contributions_are_added_at_year_end_and_total_exactly() {
    let s = Scenario {
        current_age: 35,
        retirement_age: 65,
        plan_to_age: 65,
        annual_contribution: usd(1_000_000),
        ..base()
    };
    let p = project(&s).unwrap();
    assert_eq!(p.balance_at_retirement.minor(), 30 * 1_000_000);
    assert_eq!(p.rows[0].start_balance.minor(), 0);
    assert_eq!(p.rows[0].end_balance.minor(), 1_000_000);
    assert!(p.success && p.depleted_age.is_none());
    // contributions that grow 3% a year (also added at year end)
    let g = Scenario {
        contribution_growth_pct: dec("3"),
        current_age: 60,
        retirement_age: 63,
        plan_to_age: 63,
        annual_contribution: usd(100_000),
        ..base()
    };
    let rows = project(&g).unwrap().rows;
    assert_eq!(rows[0].contribution.minor(), 100_000);
    assert_eq!(rows[1].contribution.minor(), 103_000);
    assert_eq!(rows[2].contribution.minor(), 106_090);
}

#[test]
fn growth_compounds_annually_and_rounds_each_year_half_even() {
    let s = Scenario {
        current_age: 55,
        retirement_age: 65,
        plan_to_age: 65,
        current_savings: usd(10_000_000),
        return_before_pct: dec("5"),
        ..base()
    };
    let p = project(&s).unwrap();
    // 100,000 x 1.05^10 = 162,889.4627...; per-year rounding may differ by a few minor units, not more
    assert!(
        (p.balance_at_retirement.minor() - 16_288_946).abs() <= 6,
        "{}",
        p.balance_at_retirement.minor()
    );
    assert_eq!(p.rows[0].growth.minor(), 500_000);
    // the half-cent case rounds to even: 121,550.625 -> 121,550.62
    assert_eq!(
        p.rows[3].end_balance.minor(),
        12_155_062,
        "12,155,062.5 rounds to the even neighbour"
    );
    check_identities(&p);
    // negative returns are allowed (a bad decade), and balances still never go below zero
    let bad = Scenario {
        return_before_pct: dec("-5"),
        ..s.clone()
    };
    let pb = project(&bad).unwrap();
    assert!(pb.balance_at_retirement.minor() < 10_000_000);
    check_identities(&pb);
}

#[test]
fn spending_and_other_income_are_indexed_to_inflation_from_today() {
    let s = Scenario {
        current_age: 35,
        retirement_age: 65,
        plan_to_age: 66,
        current_savings: usd(1_000_000_000),
        spending_today: usd(1_000_000),
        inflation_pct: dec("3"),
        ..base()
    };
    let p = project(&s).unwrap();
    // 10,000.00 x 1.03^30 = 24,272.62
    assert_eq!(p.first_year_need.minor(), 2_427_262);
    let second = p.rows.iter().find(|r| r.age == 66).unwrap().need.minor();
    assert!((second - 2_500_080).abs() <= 2, "{second}"); // x 1.03 again (24,272.62 x 1.03 = 25,000.80)
                                                          // balance at retirement in today's money divides out 30 years of inflation
    assert_eq!(p.balance_at_retirement.minor(), 1_000_000_000);
    assert!(
        (p.balance_at_retirement_real.minor() - 411_986_000).abs() < 2_000_000,
        "{}",
        p.balance_at_retirement_real.minor()
    );

    let o = Scenario {
        current_age: 60,
        retirement_age: 65,
        plan_to_age: 70,
        current_savings: usd(100_000_000),
        spending_today: usd(4_000_000),
        other_income_today: usd(1_500_000),
        other_income_start_age: 67,
        ..base()
    };
    let p = project(&o).unwrap();
    let need = |a: u32| p.rows.iter().find(|r| r.age == a).unwrap().need.minor();
    assert_eq!(
        (need(65), need(66), need(67), need(70)),
        (4_000_000, 4_000_000, 2_500_000, 2_500_000),
        "other income starts at 67"
    );
    let big = Scenario {
        other_income_today: usd(9_000_000),
        other_income_start_age: 65,
        ..o.clone()
    };
    assert_eq!(
        project(&big).unwrap().first_year_need.minor(),
        0,
        "other income can cover everything; the need never goes negative"
    );
}

#[test]
fn todays_money_column_tracks_inflation() {
    let s = Scenario {
        current_age: 40,
        retirement_age: 65,
        plan_to_age: 65,
        current_savings: usd(10_000_000),
        return_before_pct: dec("2"),
        inflation_pct: dec("2"),
        ..base()
    };
    for r in project(&s).unwrap().rows.iter().take(10) {
        assert!(
            (r.end_balance_real.minor() - 10_000_000).abs() <= 12,
            "age {}: {}",
            r.age,
            r.end_balance_real.minor()
        );
    }
}

#[test]
fn the_spending_solver_is_exact_at_the_boundary() {
    let s = Scenario {
        current_savings: usd(10_000_000),
        ..base()
    };
    let max = max_sustainable_spending(&s).unwrap();
    assert_eq!(
        max.minor(),
        10_000_000 / 21,
        "$100,000 over 21 years (ages 65 through 85) with no growth"
    );
    assert!(
        project(&Scenario {
            spending_today: max,
            ..s.clone()
        })
        .unwrap()
        .success
    );
    assert!(
        !project(&Scenario {
            spending_today: usd(max.minor() + 1),
            ..s.clone()
        })
        .unwrap()
        .success,
        "one minor unit more does not last"
    );
    // with growth the answer rises, never falls
    let g = Scenario {
        return_after_pct: dec("4"),
        ..s.clone()
    };
    assert!(max_sustainable_spending(&g).unwrap().minor() > max.minor());
    // with nothing saved there is nothing to spend
    assert_eq!(max_sustainable_spending(&base()).unwrap().minor(), 0);
}

#[test]
fn the_savings_solver_finds_the_smallest_sufficient_extra() {
    // 10 years to save for 21 years (ages 65 through 85) of $10,000: needs $210,000 => $21,000 a year
    let s = Scenario {
        current_age: 55,
        retirement_age: 65,
        plan_to_age: 85,
        spending_today: usd(1_000_000),
        ..base()
    };
    let need = additional_contribution_needed(&s).unwrap().unwrap();
    assert_eq!(need.minor(), 2_100_000);
    let with = |x: i64| {
        project(&Scenario {
            annual_contribution: usd(x),
            ..s.clone()
        })
        .unwrap()
        .success
    };
    assert!(with(need.minor()) && !with(need.minor() - 1));
    // already on track => zero
    let fine = Scenario {
        current_savings: usd(50_000_000),
        ..s.clone()
    };
    assert_eq!(
        additional_contribution_needed(&fine)
            .unwrap()
            .unwrap()
            .minor(),
        0
    );
    // an impossible ask is reported as unreachable, not as a wrong number
    let silly = Scenario {
        spending_today: usd(90_000_000_000),
        ..s
    };
    assert!(additional_contribution_needed(&silly).unwrap().is_none());
}

#[test]
fn analysis_bundles_sensitivity_in_a_sensible_order() {
    let s = Scenario {
        current_age: 40,
        retirement_age: 65,
        plan_to_age: 90,
        current_savings: usd(5_000_000),
        annual_contribution: usd(1_200_000),
        return_before_pct: dec("6"),
        return_after_pct: dec("4"),
        inflation_pct: dec("2.5"),
        spending_today: usd(4_000_000),
        ..base()
    };
    let a = analyze(&s).unwrap();
    assert_eq!(a.sensitivity.len(), 3);
    let by = |l: &str| a.sensitivity.iter().find(|x| x.label.contains(l)).unwrap();
    assert!(by("lower").final_balance_real.minor() <= by("entered").final_balance_real.minor());
    assert!(by("entered").final_balance_real.minor() <= by("higher").final_balance_real.minor());
    assert_eq!(
        by("entered").final_balance_real.minor(),
        a.projection.final_balance_real.minor(),
        "'as entered' is the headline projection"
    );
    assert!(a.sustainable_spending_today.minor() > 0);
    if a.projection.success {
        assert_eq!(a.additional_annual_contribution_needed.unwrap().minor(), 0);
    }
}

#[test]
fn inputs_are_validated() {
    let ok = base();
    assert!(project(&ok).is_ok());
    let bad = |f: &dyn Fn(&mut Scenario)| {
        let mut s = base();
        f(&mut s);
        assert!(project(&s).is_err());
        assert!(max_sustainable_spending(&s).is_err());
    };
    bad(&|s| s.current_age = 17);
    bad(&|s| s.retirement_age = 60);
    bad(&|s| s.retirement_age = 111);
    bad(&|s| s.plan_to_age = 64);
    bad(&|s| s.return_before_pct = dec("60"));
    bad(&|s| s.return_after_pct = dec("-21"));
    bad(&|s| s.inflation_pct = dec("20"));
    bad(&|s| s.inflation_pct = dec("-1"));
    bad(&|s| s.return_before_pct = dec("5.12345"));
    bad(&|s| s.current_savings = usd(-1));
    bad(&|s| s.annual_contribution = usd(-1));
    bad(&|s| s.spending_today = Money::new(cur("EUR"), 1));
}

#[test]
fn saved_scenarios_round_trip_and_defaults_come_from_the_ledger() {
    let mut t = setup();
    let s = Scenario {
        current_savings: usd(1_234_500),
        return_before_pct: dec("6.5"),
        ..base()
    };
    let id = save(t.conn(), "Plan A", &s).unwrap();
    assert_eq!(
        save(t.conn(), "plan a", &s).unwrap(),
        id,
        "names are case-insensitive; saving again overwrites"
    );
    let listed = list(t.conn()).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].scenario.current_savings.minor(), 1_234_500);
    assert_eq!(listed[0].scenario.return_before_pct, dec("6.5"));
    assert_eq!(get(t.conn(), id).unwrap().name, "Plan A");
    assert!(save(t.conn(), " ", &s).is_err());
    assert!(
        save(
            t.conn(),
            "bad",
            &Scenario {
                current_age: 5,
                ..s.clone()
            }
        )
        .is_err(),
        "invalid scenarios are not saved"
    );
    delete(t.conn(), id).unwrap();
    assert!(delete(t.conn(), id).is_err());

    t.checking("Checking", 999_999);
    t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(5_000_000),
    );
    t.account(
        "IRA",
        AccountKind::Asset,
        "retirement",
        "USD",
        Some(2_000_000),
    );
    t.account(
        "House",
        AccountKind::Asset,
        "property",
        "USD",
        Some(30_000_000),
    );
    t.account(
        "Euro fund",
        AccountKind::Asset,
        "investment",
        "EUR",
        Some(1_000),
    );
    let d = defaults(t.conn(), cur("USD"), "2026-06-30").unwrap();
    assert_eq!(
        d.suggested_savings.minor(),
        7_000_000,
        "investment and retirement accounts only; not cash or property"
    );
    assert_eq!(
        d.missing_rates,
        vec!["EUR->USD".to_string()],
        "unconvertible money is flagged, not guessed"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn spending_more_never_helps_and_every_row_adds_up(
        savings in 0i64..2_000_000_000, contrib in 0i64..50_000_000, spend in 0i64..30_000_000, extra in 1i64..5_000_000,
        rb in -5i64..12, ra in -5i64..10, infl in 0i64..8, years in 1u32..35,
    ) {
        let s = Scenario {
            current_age: 40, retirement_age: 40 + years, plan_to_age: 40 + years + 25, current_savings: usd(savings), annual_contribution: usd(contrib),
            return_before_pct: rust_decimal::Decimal::new(rb, 0), return_after_pct: rust_decimal::Decimal::new(ra, 0),
            inflation_pct: rust_decimal::Decimal::new(infl, 0), spending_today: usd(spend), ..base()
        };
        let p = project(&s).unwrap();
        for r in &p.rows {
            prop_assert!(r.end_balance.minor() >= 0);
            prop_assert!(r.end_balance.minor() == r.start_balance.minor() + r.growth.minor() + r.contribution.minor() - r.withdrawal.minor());
        }
        let more = project(&Scenario { spending_today: usd(spend + extra), ..s.clone() }).unwrap();
        prop_assert!(more.final_balance.minor() <= p.final_balance.minor(), "more spending cannot leave more money");
        prop_assert!(!(more.success && !p.success), "if the bigger spend lasts, the smaller one must too");
    }
}
