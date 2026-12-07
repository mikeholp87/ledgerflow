#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 4d: investments (lots, cost basis, gains, mark-to-market).
mod common;
use common::*;
use finance_core::Money;
use ledger::investments::*;
use ledger::*;
use proptest::prelude::{any, prop_assert, prop_assert_eq, proptest, ProptestConfig};

fn setup_inv() -> (T, i64, i64) {
    let mut t = setup();
    let b = t.account(
        "Brokerage",
        AccountKind::Asset,
        "brokerage",
        "USD",
        Some(1_000_000),
    );
    let s = create_security(t.conn(), "aapl", "Apple", cur("USD"), "stock").unwrap();
    (t, b, s)
}

fn tr(b: i64, s: i64, date: &str, qty: &str, price: &str, fee: i64) -> TradeRequest {
    TradeRequest {
        brokerage_account_id: b,
        security_id: s,
        date: date.into(),
        quantity: qty.into(),
        price: price.into(),
        fee: Some(usd(fee)),
        note: String::new(),
    }
}

fn nw(t: &mut T, d: &str) -> i64 {
    balances::net_worth(t.conn(), cur("USD"), d)
        .unwrap()
        .net_worth
        .minor()
}

fn pos(t: &mut T, d: &str) -> Position {
    portfolio(t.conn(), d)
        .unwrap()
        .positions
        .into_iter()
        .next()
        .unwrap()
}

#[test]
fn worked_example_buys_a_mark_and_a_fifo_sale_agree_with_hand_arithmetic() {
    let (mut t, b, s) = setup_inv();
    assert_eq!(
        list_securities(t.conn()).unwrap()[0].symbol,
        "AAPL",
        "symbols are upper-cased"
    );
    let nw0 = nw(&mut t, "2026-12-31");

    // buy 10 @ 150.00 + $5 fee: cost 1,505.00 (the fee is part of the lot's cost)
    let b1 = buy(t.conn(), &tr(b, s, "2026-01-10", "10", "150.00", 500)).unwrap();
    assert_eq!((b1.gross.minor(), b1.cash.minor()), (150_000, 150_500));
    assert_eq!(t.balance(b).ledger.minor(), 1_000_000 - 150_500);
    assert_eq!(
        nw(&mut t, "2026-12-31"),
        nw0,
        "buying changes where money sits, not net worth"
    );
    // buy 5 @ 160.00, no fee
    buy(t.conn(), &tr(b, s, "2026-02-10", "5", "160.00", 0)).unwrap();
    let p = pos(&mut t, "2026-02-10");
    assert_eq!((p.quantity.as_str(), p.cost_basis.minor()), ("15", 230_500));
    assert!(
        p.market_value.is_none() && p.unrealized.is_none(),
        "no price: unknown, not zero"
    );
    assert_eq!(
        portfolio(t.conn(), "2026-02-10").unwrap().totals[0].unpriced,
        1
    );

    // price 170.00 => market 2,550.00, unrealised +245.00 (10.6%)
    set_price(t.conn(), s, "2026-03-01", "170.00").unwrap();
    let p = pos(&mut t, "2026-03-01");
    assert_eq!(p.market_value.unwrap().minor(), 255_000);
    assert_eq!(p.unrealized.unwrap().minor(), 24_500);
    assert_eq!(p.unrealized_pct.as_deref(), Some("10.6"));
    assert!(p.needs_refresh);
    let marks = mark_to_market(t.conn(), "2026-03-01").unwrap();
    assert_eq!(marks.len(), 1);
    assert_eq!(
        nw(&mut t, "2026-12-31"),
        nw0 + 24_500,
        "net worth now shows the unrealised gain"
    );
    assert!(!pos(&mut t, "2026-03-01").needs_refresh);
    assert!(
        mark_to_market(t.conn(), "2026-03-01").unwrap().is_empty(),
        "nothing to update twice"
    );

    // sell 12 @ 180.00, fee 6.00: gross 2,160.00, net 2,154.00
    let sale = sell(t.conn(), &tr(b, s, "2026-03-15", "12", "180.00", 600)).unwrap();
    assert_eq!((sale.gross.minor(), sale.cash.minor()), (216_000, 215_400));
    // FIFO: all 10 of lot 1 (cost 150,500) + 2 of lot 2 (80,000 x 2/5 = 32,000); realised = 215,400 - 182,500
    assert_eq!(sale.realized_gain.unwrap().minor(), 32_900);
    let lots = lots(t.conn(), 1).unwrap();
    assert_eq!(lots.len(), 1);
    assert_eq!(
        (
            lots[0].quantity_remaining.as_str(),
            lots[0].cost_remaining.minor()
        ),
        ("3", 48_000)
    );
    // ledger: the holding carried 2,550.00 for 15 shares; 12 of them remove 2,040.00
    assert_eq!(
        t.balance(b).ledger.minor(),
        1_000_000 - 150_500 - 80_000 + 215_400
    );
    let hold: i64 = pos(&mut t, "2026-03-15").book_value.minor();
    assert_eq!(hold, 255_000 - 204_000);
    // net worth moved by the gain over market (12,000) less the fee (600)
    assert_eq!(nw(&mut t, "2026-12-31"), nw0 + 24_500 + 12_000 - 600);
    // gains never became income; only the fee is an expense
    let flow = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
    assert_eq!(flow.income.minor(), 0);
    assert_eq!(flow.expenses.minor(), 600);
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());

    let port = portfolio(t.conn(), "2026-12-31").unwrap();
    assert_eq!(port.totals[0].realized.minor(), 32_900);
    assert_eq!(port.realized_by_year[0].year, "2026");
    assert_eq!(port.realized_by_year[0].realized.minor(), 32_900);
    let tr_list = trades(t.conn(), None).unwrap();
    assert_eq!(tr_list.len(), 3);
    assert_eq!(tr_list[0].kind, "sell");
    assert_eq!(tr_list[0].realized_gain.unwrap().minor(), 32_900);
}

#[test]
fn selling_everything_closes_the_position_and_empties_the_holding_account() {
    let (mut t, b, s) = setup_inv();
    buy(t.conn(), &tr(b, s, "2026-01-10", "10", "100.00", 0)).unwrap();
    set_price(t.conn(), s, "2026-02-01", "130.00").unwrap();
    mark_to_market(t.conn(), "2026-02-01").unwrap();
    sell(t.conn(), &tr(b, s, "2026-02-02", "10", "130.00", 0)).unwrap();
    let p = pos(&mut t, "2026-02-02");
    assert!(p.closed);
    assert_eq!(
        p.book_value.minor(),
        0,
        "the whole carrying value left the holding account, to the cent"
    );
    assert_eq!(p.realized.minor(), 30_000);
    assert_eq!(
        t.balance(b).ledger.minor(),
        1_000_000 + 30_000,
        "cash is back with the gain"
    );
    let e = sell(t.conn(), &tr(b, s, "2026-02-03", "1", "130.00", 0)).unwrap_err();
    assert!(e.to_string().contains("you hold 0"), "{e}");
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn a_loss_is_a_negative_valuation_change_not_an_expense() {
    let (mut t, b, s) = setup_inv();
    buy(t.conn(), &tr(b, s, "2026-01-10", "10", "100.00", 0)).unwrap();
    let r = sell(t.conn(), &tr(b, s, "2026-01-20", "10", "80.00", 200)).unwrap();
    assert_eq!(
        r.realized_gain.unwrap().minor(),
        -20_000 - 200,
        "loss on cost, plus the fee"
    );
    assert_eq!(t.balance(b).ledger.minor(), 1_000_000 - 100_000 + 79_800);
    let flow = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-12-31").unwrap();
    assert_eq!((flow.income.minor(), flow.expenses.minor()), (0, 200));
}

#[test]
fn fractional_quantities_round_half_even_and_lots_conserve_cost() {
    let (mut t, b, s) = setup_inv();
    // 0.33333333 x 10.01 = 3.3366666... => 3.34 ; fee 0.01
    let r = buy(t.conn(), &tr(b, s, "2026-01-01", "0.33333333", "10.01", 1)).unwrap();
    assert_eq!((r.gross.minor(), r.cash.minor()), (334, 335));
    buy(t.conn(), &tr(b, s, "2026-01-02", "0.5", "10.00", 0)).unwrap();
    let before: i64 = lots(t.conn(), 1)
        .unwrap()
        .iter()
        .map(|l| l.cost_remaining.minor())
        .sum();
    assert_eq!(before, 335 + 500);
    let sale = sell(t.conn(), &tr(b, s, "2026-01-03", "0.4", "11.00", 0)).unwrap();
    let after: i64 = lots(t.conn(), 1)
        .unwrap()
        .iter()
        .map(|l| l.cost_remaining.minor())
        .sum();
    let sold_cost: i64 = t
        .conn()
        .query_row("SELECT SUM(cost_minor) FROM lot_disposals", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(after + sold_cost, before, "cost is conserved to the cent");
    let proceeds: i64 = t
        .conn()
        .query_row("SELECT SUM(proceeds_minor) FROM lot_disposals", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        proceeds,
        sale.cash.minor(),
        "proceeds are split exactly, none lost"
    );
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn voiding_the_latest_trade_restores_lots_and_the_ledger() {
    let (mut t, b, s) = setup_inv();
    let b1 = buy(t.conn(), &tr(b, s, "2026-01-10", "10", "100.00", 0)).unwrap();
    let b2 = buy(t.conn(), &tr(b, s, "2026-01-11", "5", "100.00", 0)).unwrap();
    let sale = sell(t.conn(), &tr(b, s, "2026-01-12", "12", "110.00", 0)).unwrap();
    assert!(
        void_last_trade(t.conn(), b2.txn_id, "x").is_err(),
        "not the latest"
    );
    assert!(
        void_last_trade(t.conn(), sale.txn_id, " ").is_err(),
        "needs a reason"
    );
    let cash_after_sale = t.balance(b).ledger.minor();
    void_last_trade(t.conn(), sale.txn_id, "entered twice").unwrap();
    assert_eq!(t.balance(b).ledger.minor(), cash_after_sale - 132_000);
    let ls = lots(t.conn(), 1).unwrap();
    assert_eq!(
        ls.iter()
            .map(|l| l.quantity_remaining.clone())
            .collect::<Vec<_>>(),
        vec!["10", "5"]
    );
    assert_eq!(
        ls.iter().map(|l| l.cost_remaining.minor()).sum::<i64>(),
        150_000
    );
    assert!(void_last_trade(t.conn(), sale.txn_id, "again").is_err());
    void_last_trade(t.conn(), b2.txn_id, "wrong").unwrap();
    void_last_trade(t.conn(), b1.txn_id, "wrong").unwrap();
    assert_eq!(t.balance(b).ledger.minor(), 1_000_000);
    assert!(lots(t.conn(), 1).unwrap().is_empty());
    assert!(
        portfolio(t.conn(), "2026-12-31")
            .unwrap()
            .positions
            .is_empty(),
        "a position with only voided trades disappears"
    );
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
    // the history is kept
    assert_eq!(
        trades(t.conn(), None)
            .unwrap()
            .iter()
            .filter(|x| x.voided)
            .count(),
        3
    );
}

#[test]
fn trades_are_validated() {
    let (mut t, b, s) = setup_inv();
    let eur_b = t.account(
        "Euro broker",
        AccountKind::Asset,
        "brokerage",
        "EUR",
        Some(1000),
    );
    assert!(
        buy(t.conn(), &tr(eur_b, s, "2026-01-01", "1", "1", 0)).is_err(),
        "currency mismatch"
    );
    let cash = t.checking("Checking", 100_000);
    buy(t.conn(), &tr(cash, s, "2026-01-01", "1", "10.00", 0)).unwrap(); // a plain cash account may fund a purchase
    for (q, p) in [
        ("0", "1"),
        ("-1", "1"),
        ("1.123456789", "1"),
        ("abc", "1"),
        ("1", "0"),
        ("1", "1.123456789"),
        ("1e3", "1"),
        ("1", ""),
    ] {
        assert!(
            buy(t.conn(), &tr(b, s, "2026-01-02", q, p, 0)).is_err(),
            "{q} @ {p}"
        );
    }
    assert!(buy(
        t.conn(),
        &TradeRequest {
            fee: Some(usd(-1)),
            ..tr(b, s, "2026-01-02", "1", "1", 0)
        }
    )
    .is_err());
    assert!(buy(
        t.conn(),
        &TradeRequest {
            fee: Some(Money::new(cur("EUR"), 1)),
            ..tr(b, s, "2026-01-02", "1", "1", 0)
        }
    )
    .is_err());
    assert!(buy(t.conn(), &tr(b, s, "2026-13-02", "1", "1", 0)).is_err());
    assert!(
        buy(t.conn(), &tr(b, 999, "2026-01-02", "1", "1", 0)).is_err(),
        "unknown security"
    );
    assert!(
        create_security(t.conn(), "AAPL", "", cur("USD"), "stock").is_err(),
        "duplicate symbol"
    );
    assert!(create_security(t.conn(), "bad sym", "", cur("USD"), "stock").is_err());
    assert!(create_security(t.conn(), "X", "", cur("USD"), "lottery").is_err());
    assert!(set_price(t.conn(), s, "2026-01-01", "-3").is_err());
    // order: a trade dated before the holding's latest trade is refused
    buy(t.conn(), &tr(b, s, "2026-03-01", "1", "10.00", 0)).unwrap();
    let e = buy(t.conn(), &tr(b, s, "2026-02-01", "1", "10.00", 0)).unwrap_err();
    assert!(e.to_string().contains("date order"), "{e}");
    // and before a recorded value
    set_price(t.conn(), s, "2026-04-01", "12.00").unwrap();
    mark_to_market(t.conn(), "2026-04-01").unwrap();
    let e = buy(t.conn(), &tr(b, s, "2026-03-15", "1", "10.00", 0)).unwrap_err();
    assert!(e.to_string().contains("value was already recorded"), "{e}");
    // a holding account cannot itself be traded from
    let holding = pos(&mut t, "2026-12-31").holding_account_id;
    assert!(buy(t.conn(), &tr(holding, s, "2026-05-01", "1", "10.00", 0)).is_err());
    // and marking an earlier date than the last valuation is refused with the symbol named
    buy(t.conn(), &tr(b, s, "2026-05-01", "1", "10.00", 0)).unwrap();
    set_price(t.conn(), s, "2026-03-30", "11.00").unwrap();
    let e = mark_to_market(t.conn(), "2026-03-30").unwrap_err();
    assert!(
        e.to_string().starts_with("AAPL:") && e.to_string().contains("date order"),
        "{e}"
    );
}

#[test]
fn allocation_and_unpriced_positions() {
    let (mut t, b, s) = setup_inv();
    let etf = create_security(t.conn(), "VTI", "Total market", cur("USD"), "etf").unwrap();
    let crypto = create_security(t.conn(), "BTC", "", cur("USD"), "crypto").unwrap();
    buy(t.conn(), &tr(b, s, "2026-01-01", "10", "100.00", 0)).unwrap();
    buy(t.conn(), &tr(b, etf, "2026-01-01", "10", "100.00", 0)).unwrap();
    buy(t.conn(), &tr(b, crypto, "2026-01-01", "1", "50.00", 0)).unwrap();
    set_price(t.conn(), s, "2026-02-01", "300.00").unwrap();
    set_price(t.conn(), etf, "2026-02-01", "100.00").unwrap();
    let p = portfolio(t.conn(), "2026-02-01").unwrap();
    assert_eq!(p.totals[0].unpriced, 1, "BTC has no price");
    assert_eq!(p.totals[0].market_value.minor(), 300_000 + 100_000);
    let alloc: Vec<(String, String)> = p
        .allocation
        .iter()
        .map(|a| (a.kind.clone(), a.pct.clone()))
        .collect();
    assert_eq!(
        alloc,
        vec![
            ("etf".into(), "25.0".into()),
            ("stock".into(), "75.0".into())
        ]
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn any_sequence_of_trades_keeps_the_ledger_balanced_and_lots_conserved(
        ops in proptest::collection::vec((any::<bool>(), 1u32..2_000_000, 1u32..50_000, 0i64..2_000), 1..14)
    ) {
        let (mut t, b, s) = setup_inv();
        let mut held = rust_decimal::Decimal::ZERO;
        let (mut cost_in, mut cost_out) = (0i64, 0i64);
        for (i, (is_buy, q, p, fee)) in ops.into_iter().enumerate() {
            let qty = rust_decimal::Decimal::new(i64::from(q), 4);
            let price = rust_decimal::Decimal::new(i64::from(p), 2);
            let date = format!("2026-{:02}-{:02}", 1 + i / 28, 1 + i % 28);
            let req = TradeRequest { brokerage_account_id: b, security_id: s, date, quantity: qty.to_string(), price: price.to_string(), fee: Some(usd(fee)), note: String::new() };
            if is_buy {
                if let Ok(r) = buy(t.conn(), &req) { held += qty; cost_in += r.cash.minor(); }
            } else if qty <= held {
                if let Ok(r) = sell(t.conn(), &req) {
                    held -= qty;
                    let _ = r;
                }
            }
        }
        let _ = &mut cost_out;
        prop_assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
        let rem: rust_decimal::Decimal = lots(t.conn(), 1).map(|ls| ls.iter().map(|l| l.quantity_remaining.parse::<rust_decimal::Decimal>().unwrap()).sum()).unwrap_or_default();
        prop_assert_eq!(rem, held);
        let remaining_cost: i64 = lots(t.conn(), 1).map(|ls| ls.iter().map(|l| l.cost_remaining.minor()).sum()).unwrap_or(0);
        let sold_cost: i64 = t.conn().query_row("SELECT COALESCE(SUM(cost_minor),0) FROM lot_disposals", [], |r| r.get(0)).unwrap();
        prop_assert_eq!(remaining_cost + sold_cost, cost_in, "every cent of cost is either still held or was matched to a sale");
        if held.is_zero() {
            let book = portfolio(t.conn(), "2026-12-31").unwrap().positions.first().map_or(0, |p| p.book_value.minor());
            prop_assert_eq!(book, 0);
        }
    }
}
