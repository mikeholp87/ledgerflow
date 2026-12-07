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
