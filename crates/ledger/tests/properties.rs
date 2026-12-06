#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Property tests: random operation sequences must preserve ledger invariants.
mod common;
use common::*;
use ledger::*;
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Op {
    Income {
        acct: usize,
        amt: i64,
    },
    Expense {
        acct: usize,
        amt: i64,
        split: (i64, i64),
    },
    Refund {
        acct: usize,
        amt: i64,
    },
    Transfer {
        from: usize,
        to: usize,
        amt: i64,
    },
    Void {
        which: usize,
    },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..3, 1i64..5_000_000).prop_map(|(acct, amt)| Op::Income { acct, amt }),
        (0usize..3, 1i64..5_000_000, (1i64..1000, 1i64..1000))
            .prop_map(|(acct, amt, split)| Op::Expense { acct, amt, split }),
        (0usize..3, 1i64..100_000).prop_map(|(acct, amt)| Op::Refund { acct, amt }),
        (0usize..3, 0usize..3, 1i64..5_000_000).prop_map(|(from, to, amt)| Op::Transfer {
            from,
            to,
            amt
        }),
        (0usize..50).prop_map(|which| Op::Void { which }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    #[test]
    fn invariants_hold_for_random_histories(ops in prop::collection::vec(op(), 1..40)) {
        let mut t = setup();
        let accts = [
            t.checking("A", 100_000),
            t.account("B", AccountKind::Asset, "savings", "USD", Some(50_000)),
            t.account("C", AccountKind::Liability, "credit_card", "USD", Some(20_000)),
        ];
        let opening_nw: i64 = 100_000 + 50_000 - 20_000;
        let (inc, food) = (t.category("Salary"), t.category("Food and groceries"));
        let (mut income_total, mut expense_total) = (0i64, 0i64);
        let mut live: Vec<(i64, i64, i64)> = vec![]; // (entry id, income delta, expense delta)

        for o in ops {
            let m = meta("2026-03-15");
            match o {
                Op::Income { acct, amt } => {
                    let id = tx::record_income(t.conn(), &single(m, accts[acct], inc, usd(amt))).unwrap();
                    income_total += amt; live.push((id, amt, 0));
                }
                Op::Expense { acct, amt, split: (a, b) } => {
                    // split into two lines that must add back to the total exactly
                    let first = (amt * a / (a + b)).max(1).min(amt.max(2) - 1);
                    if amt < 2 { continue; }
                    let r = tx::CategorizedTx { meta: m, account_id: accts[acct], splits: vec![
                        Split { category_id: food, amount: usd(first), memo: String::new() },
                        Split { category_id: food, amount: usd(amt - first), memo: String::new() },
                    ]};
                    let id = tx::record_expense(t.conn(), &r).unwrap();
                    expense_total += amt; live.push((id, 0, amt));
                }
                Op::Refund { acct, amt } => {
                    let id = tx::record_refund(t.conn(), &single(m, accts[acct], food, usd(amt))).unwrap();
                    expense_total -= amt; live.push((id, 0, -amt));
                }
                Op::Transfer { from, to, amt } => {
                    let r = tx::record_transfer(t.conn(), &tx::TransferTx { meta: m, from_account: accts[from], to_account: accts[to], amount: usd(amt) });
                    prop_assert_eq!(r.is_err(), from == to);
                }
                Op::Void { which } => {
                    if live.is_empty() { continue; }
                    let (id, i, e) = live.remove(which % live.len());
                    journal::void_entry(t.conn(), id, "prop").unwrap();
                    income_total -= i; expense_total -= e;
                }
            }
        }

        // 1. every entry balances per currency, and the whole ledger sums to zero
        prop_assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
        prop_assert!(balances::ledger_trial_balance(t.conn()).unwrap().iter().all(|(_, s)| *s == 0));
        // 2. income/expense reports equal the sum of what was recorded (transfers excluded)
        let f = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
        prop_assert_eq!(f.income, usd(income_total));
        prop_assert_eq!(f.expenses, usd(expense_total));
        // 3. net worth moves by exactly income - expenses (no money created or lost by transfers)
        let nw = balances::net_worth(t.conn(), cur("USD"), "2026-12-31").unwrap();
        prop_assert_eq!(nw.net_worth, usd(opening_nw + income_total - expense_total));
    }
}
