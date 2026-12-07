//! Deterministic synthetic data for the separate demonstration vault.
//! Never called for a real workspace (the app only seeds vaults flagged `is_demo`).

use crate::accounts::*;
use crate::error::Result;
use crate::rates::set_rate;
use crate::tx::*;
use crate::types::*;
use finance_core::{Currency, Decimal, Money, RoundingPolicy};
use rusqlite::Connection;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self, lo: i64, hi: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        lo + i64::try_from((self.0 >> 33) % u64::try_from(hi - lo + 1).unwrap_or(1)).unwrap_or(0)
    }
}

fn cat(conn: &Connection, name: &str) -> Result<AccountId> {
    conn.query_row(
        "SELECT id FROM accounts WHERE name = ?1 AND kind IN ('income','expense')",
        [name],
        |r| r.get(0),
    )
    .map_err(Into::into)
}

#[allow(clippy::too_many_arguments)]
fn mk(
    conn: &mut Connection,
    name: &str,
    kind: AccountKind,
    subtype: &str,
    cur: Currency,
    inst: &str,
    opening: Option<i64>,
    rate: Option<&str>,
) -> Result<AccountId> {
    create_account(
        conn,
        &NewAccount {
            name: name.into(),
            kind,
            subtype: subtype.into(),
            currency: cur,
            institution: inst.into(),
            masked_number: "•••• 0000".into(),
            credit_limit: None,
            interest_rate: rate.map(|r| r.parse().unwrap_or(Decimal::ZERO)),
            notes: String::new(),
            icon: String::new(),
            color: String::new(),
            group_name: String::new(),
            include_in_budget: true,
            include_in_networth: true,
            opening_balance: opening.map(|m| Money::new(cur, m)),
            opening_date: opening.map(|_| "2025-12-01".to_string()),
        },
    )
}

fn meta(date: String, payee: &str, memo: &str) -> Meta {
    Meta {
        date,
        payee: Some(payee.into()),
        memo: memo.into(),
        status: Status::Cleared,
        ..Default::default()
    }
}

fn one(m: Meta, account: AccountId, category: AccountId, amount: Money) -> CategorizedTx {
    CategorizedTx {
        meta: m,
        account_id: account,
        splits: vec![Split {
            category_id: category,
            amount,
            memo: String::new(),
        }],
    }
}

/// ~13 months of plausible activity across USD and THB accounts.
pub fn seed_demo(conn: &mut Connection) -> Result<()> {
    let usd = Currency::new("USD")?;
    let thb = Currency::new("THB")?;
    let chk = mk(
        conn,
        "Everyday Checking",
        AccountKind::Asset,
        "checking",
        usd,
        "Demo Bank",
        Some(420_000),
        None,
    )?;
    let sav = mk(
        conn,
        "High-yield Savings",
        AccountKind::Asset,
        "savings",
        usd,
        "Demo Bank",
        Some(1_200_000),
        Some("4.1"),
    )?;
    let _brk = mk(
        conn,
        "Index Fund (manual value)",
        AccountKind::Asset,
        "brokerage",
        usd,
        "Demo Brokerage",
        Some(2_500_000),
        None,
    )?;
    let th = mk(
        conn,
        "Bangkok Account",
        AccountKind::Asset,
        "checking",
        thb,
        "Demo Thai Bank",
        Some(15_000_000),
        None,
    )?;
    let card = mk(
        conn,
        "Rewards Card",
        AccountKind::Liability,
        "credit_card",
        usd,
        "Demo Card Co",
        Some(85_000),
        Some("21.9"),
    )?;
    let loan = mk(
        conn,
        "Car Loan",
        AccountKind::Liability,
        "vehicle_loan",
        usd,
        "Demo Credit Union",
        Some(1_450_000),
        Some("5.0"),
    )?;
    let c = |n: &str| cat(conn, n);
    let (
        salary,
        consulting,
        housing,
        util,
        food,
        transport,
        health,
        fun,
        shop,
        travel,
        software,
        other_inc,
    ) = (
        c("Salary")?,
        c("Consulting")?,
        c("Housing")?,
        c("Utilities")?,
        c("Food and groceries")?,
        c("Transportation")?,
        c("Healthcare")?,
        c("Entertainment")?,
        c("Shopping")?,
        c("Travel")?,
        c("Software subscriptions")?,
        c("Other income")?,
    );
    let mut rng = Lcg(42);
    let mut loan_owed: i64 = 1_450_000;
    // 2025-12 .. 2026-11, then early December
    for step in 0..13 {
        let (y, m) = if step == 0 { (2025, 12) } else { (2026, step) };
        let d = |day: i64| format!("{y:04}-{m:02}-{day:02}");
        // FX rate for the month
        let fx = format!("{}.{:04}", 34 + rng.next(0, 2), rng.next(0, 9999));
        set_rate(
            conn,
            usd,
            thb,
            fx.parse().unwrap_or(Decimal::from(35)),
            &d(1),
            "demo",
        )?;
        record_income(
            conn,
            &one(
                meta(d(1), "Acme Corp", "Payroll"),
                chk,
                salary,
                Money::new(usd, 520_000),
            ),
        )?;
        if step > 0 {
            record_income(
                conn,
                &one(
                    meta(d(15), "Northwind Ltd", "Consulting invoice"),
                    chk,
                    consulting,
                    Money::new(usd, rng.next(60_000, 240_000)),
                ),
            )?;
        }
        record_transfer(
            conn,
            &TransferTx {
                meta: meta(d(2), "Savings transfer", ""),
                from_account: chk,
                to_account: sav,
                amount: Money::new(usd, 80_000),
            },
        )?;
        record_expense(
            conn,
            &one(
                meta(d(3), "Maple Apartments", "Rent"),
                chk,
                housing,
                Money::new(usd, 145_000),
            ),
        )?;
        let interest = loan_owed * 5 / 1200;
        let principal = 42_000 - interest;
        record_loan_payment(
            conn,
            &LoanPaymentTx {
                meta: meta(d(5), "Demo Credit Union", "Auto loan"),
                from_account: chk,
                loan_account: loan,
                principal: Money::new(usd, principal),
                interest: Money::new(usd, interest),
                fees: Money::zero(usd),
            },
        )?;
        loan_owed -= principal;
        record_expense(
            conn,
            &one(
                meta(d(10), "City Power & Water", ""),
                chk,
                util,
                Money::new(usd, rng.next(11_000, 19_500)),
            ),
        )?;
        record_expense(
            conn,
            &one(
                meta(d(11), "FiberNet", "Internet"),
                chk,
                util,
                Money::new(usd, 6_500),
            ),
        )?;
        for (i, (payee, amt, category)) in [
            ("StreamFlix", 1_549, fun),
            ("CodeHost Pro", 400, software),
            ("CloudNotes", 1_000, software),
        ]
        .into_iter()
        .enumerate()
        {
            record_expense(
                conn,
                &one(
                    meta(d(8 + i as i64), payee, "Subscription"),
                    card,
                    category,
                    Money::new(usd, amt),
                ),
            )?;
        }
        for (wk, day) in [4, 11, 18, 25].into_iter().enumerate() {
            let acct = if wk % 2 == 0 { card } else { chk };
            record_expense(
                conn,
                &one(
                    meta(d(day), "Fresh Market", "Groceries"),
                    acct,
                    food,
                    Money::new(usd, rng.next(6_000, 14_500)),
                ),
            )?;
        }
        record_expense(
            conn,
            &one(
                meta(d(13), "Cafe Lumen", "Dining"),
                card,
                food,
                Money::new(usd, rng.next(1_800, 6_500)),
            ),
        )?;
        record_expense(
            conn,
            &one(
                meta(d(14), "Metro Transit", ""),
                chk,
                transport,
                Money::new(usd, rng.next(4_000, 9_000)),
            ),
        )?;
        if step % 3 == 1 {
            record_expense(
                conn,
                &CategorizedTx {
                    meta: meta(d(19), "Outlet Mall", "Split purchase"),
                    account_id: card,
                    splits: vec![
                        Split {
                            category_id: shop,
                            amount: Money::new(usd, rng.next(4_000, 9_000)),
                            memo: "clothes".into(),
                        },
                        Split {
                            category_id: health,
                            amount: Money::new(usd, rng.next(1_500, 4_000)),
                            memo: "pharmacy".into(),
                        },
                    ],
                },
            )?;
        }
        if step % 4 == 2 {
            record_expense(
                conn,
                &one(
                    meta(d(21), "SkyJet", "Flight"),
                    card,
                    travel,
                    Money::new(usd, rng.next(30_000, 60_000)),
                ),
            )?;
        }
        if step == 5 {
            record_refund(
                conn,
                &one(
                    meta(d(22), "Outlet Mall", "Return"),
                    card,
                    shop,
                    Money::new(usd, 3_250),
                ),
            )?;
            record_income(
                conn,
                &one(
                    meta(d(23), "Tax office", "Refund"),
                    chk,
                    other_inc,
                    Money::new(usd, 41_200),
                ),
            )?;
        }
        if step % 3 == 0 && step > 0 {
            record_fx_transfer(
                conn,
                &FxTransferTx {
                    meta: meta(d(16), "Wise", "Monthly top-up"),
                    from_account: chk,
                    to_account: th,
                    sent: Money::new(usd, 100_000),
                    received: Money::new(usd, 100_000).convert(
                        thb,
                        fx.parse().unwrap_or(Decimal::from(35)),
                        RoundingPolicy::HalfEven,
                    )?,
                    fee: Some(Money::new(usd, 500)),
                    rate: None,
                },
            )?;
        }
        if step > 0 {
            record_transfer(
                conn,
                &TransferTx {
                    meta: meta(d(26), "Card payment", "Statement balance"),
                    from_account: chk,
                    to_account: card,
                    amount: Money::new(usd, 120_000),
                },
            )?;
        }
    }
    Ok(())
}

/// Phase 2 demo data (budget, bills, subscriptions, goals, one completed reconciliation). Idempotent:
/// does nothing if the demo already has a budget. Only ever called for the flagged demo vault.
pub fn seed_demo_planning(conn: &mut Connection, today: &str) -> Result<()> {
    use crate::{budget, goals, reconcile, recurring};
    if !budget::list_budgets(conn, true)?.is_empty() {
        return Ok(());
    }
    let usd = Currency::new("USD")?;
    let today_d = crate::types::parse_date(today)?;
    let ym = |back: i64| {
        crate::dateutil::ym_add(
            &format!("{:04}-{:02}", today_d.year(), u8::from(today_d.month())),
            -back,
        )
    };
    let find = |conn: &Connection, name: &str| -> Result<AccountId> {
        conn.query_row("SELECT id FROM accounts WHERE name = ?1", [name], |r| {
            r.get(0)
        })
        .map_err(Into::into)
    };
    let (chk, sav, card) = (
        find(conn, "Everyday Checking")?,
        find(conn, "High-yield Savings")?,
        find(conn, "Rewards Card")?,
    );

    // Budget with rollover of unused money, planned for the last 6 months and the next one.
    let b = budget::create_budget(
        conn,
        &budget::NewBudget {
            name: "Household budget".into(),
            method: "category".into(),
            scope: "all".into(),
            period_kind: "monthly".into(),
            custom_start: None,
            custom_end: None,
            currency: usd,
            rollover_mode: "unused".into(),
            start_period: ym(6)?,
        },
    )?;
    let plan: [(&str, i64); 8] = [
        ("Salary", 520_000),
        ("Housing", 145_000),
        ("Utilities", 25_000),
        ("Food and groceries", 70_000),
        ("Transportation", 8_000),
        ("Entertainment", 3_000),
        ("Software subscriptions", 2_000),
        ("Travel", 25_000),
    ];
    for back in (-1..=6).rev() {
        let key = ym(back)?;
        for (name, amt) in plan {
            let cat = cat(conn, name)?;
            budget::set_allocation(conn, b, cat, &key, Money::new(usd, amt), None, today)?;
        }
    }

    // Recurring bills, income and subscriptions anchored near "today".
    let day = |d: u8| -> Result<String> {
        let (y, m) = (today_d.year(), u8::from(today_d.month()));
        Ok(format!(
            "{y:04}-{m:02}-{:02}",
            d.min(crate::dateutil::days_in_month(y, m))
        ))
    };
    let mk = |name: &str,
              kind: &str,
              acct: AccountId,
              to: Option<AccountId>,
              category: Option<&str>,
              payee: &str,
              minor: i64,
              freq: &str,
              anchor: String,
              sub: bool,
              auto: bool|
     -> Result<i64> {
        recurring::create_schedule(
            conn,
            &recurring::NewSchedule {
                name: name.into(),
                kind: kind.into(),
                account_id: acct,
                to_account_id: to,
                category_id: category.map(|c| cat(conn, c)).transpose()?,
                payee: payee.into(),
                amount: Money::new(usd, minor),
                variable: false,
                frequency: freq.into(),
                every_n: 1,
                custom_unit: None,
                anchor_date: anchor,
                end_date: None,
                auto_post: auto,
                reminder_days: 3,
                is_subscription: sub,
                classification: "personal".into(),
                memo: String::new(),
            },
        )
    };
    mk(
        "Rent",
        "expense",
        chk,
        None,
        Some("Housing"),
        "Maple Apartments",
        145_000,
        "monthly",
        day(3)?,
        false,
        false,
    )?;
    mk(
        "Payroll",
        "income",
        chk,
        None,
        Some("Salary"),
        "Acme Corp",
        520_000,
        "monthly",
        day(1)?,
        false,
        false,
    )?;
    mk(
        "Savings transfer",
        "transfer",
        chk,
        Some(sav),
        None,
        "Savings transfer",
        80_000,
        "monthly",
        day(2)?,
        false,
        false,
    )?;
    let flix = mk(
        "StreamFlix",
        "expense",
        card,
        None,
        Some("Entertainment"),
        "StreamFlix",
        1_549,
        "monthly",
        day(8)?,
        true,
        false,
    )?;
    mk(
        "CodeHost Pro",
        "expense",
        card,
        None,
        Some("Software subscriptions"),
        "CodeHost Pro",
        400,
        "monthly",
        day(9)?,
        true,
        false,
    )?;
    mk(
        "CloudNotes",
        "expense",
        card,
        None,
        Some("Software subscriptions"),
        "CloudNotes",
        1_000,
        "monthly",
        day(10)?,
        true,
        false,
    )?;
    mk(
        "Domain renewal",
        "expense",
        card,
        None,
        Some("Software subscriptions"),
        "NameShop",
        1_800,
        "annual",
        format!(
            "{:04}-{:02}-20",
            today_d.year() + i32::from(u8::from(today_d.month()) > 10),
            12
        ),
        true,
        false,
    )?;
    recurring::add_price_change(
        conn,
        flix,
        &format!("{:04}-{:02}-01", today_d.year(), u8::from(today_d.month())),
        Money::new(usd, 1_799),
    )?;
    recurring::generate(conn, today, 90)?;

    // Savings goals backed by earmarks in the savings account.
    let ef = goals::create_goal(
        conn,
        &goals::NewGoal {
            name: "Emergency fund".into(),
            target: Money::new(usd, 1_500_000),
            deadline: Some(crate::dateutil::fmt(crate::dateutil::add_months_clamped(
                today_d, 10,
            )?)),
            priority: 1,
            monthly_contribution: Some(Money::new(usd, 80_000)),
            notes: "Six months of expenses".into(),
        },
    )?;
    let trip = goals::create_goal(
        conn,
        &goals::NewGoal {
            name: "Thailand trip".into(),
            target: Money::new(usd, 300_000),
            deadline: Some(crate::dateutil::fmt(crate::dateutil::add_months_clamped(
                today_d, 6,
            )?)),
            priority: 2,
            monthly_contribution: Some(Money::new(usd, 30_000)),
            notes: String::new(),
        },
    )?;
    goals::allocate(
        conn,
        ef,
        sav,
        Money::new(usd, 900_000),
        today,
        "Initial earmark",
    )?;
    goals::allocate(
        conn,
        trip,
        sav,
        Money::new(usd, 120_000),
        today,
        "Initial earmark",
    )?;

    // One completed reconciliation of the checking account through two months ago.
    let stmt_date = {
        let (y, m) = crate::dateutil::parse_ym(&ym(2)?)?;
        format!("{y:04}-{m:02}-{:02}", crate::dateutil::days_in_month(y, m))
    };
    let closing = crate::balances::account_balances(conn, Some(&stmt_date))?
        .into_iter()
        .find(|x| x.account_id == chk)
        .map(|x| x.ledger)
        .unwrap_or(Money::zero(usd));
    let r = reconcile::start(conn, chk, &stmt_date, Money::zero(usd), closing)?;
    let ids: Vec<i64> = reconcile::view(conn, r)?
        .candidates
        .iter()
        .map(|c| c.posting_id)
        .collect();
    reconcile::set_selected(conn, r, &ids, true)?;
    reconcile::complete(conn, r, None)?;
    Ok(())
}
