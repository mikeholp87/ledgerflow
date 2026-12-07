#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod common;
use common::*;
use finance_core::{Money, RoundingPolicy};
use ledger::*;

const ALL: &str = "2026-01-01";
const END: &str = "2026-12-31";

#[test]
fn scenario_a_income_expense_transfer() {
    let mut t = setup();
    let chk = t.checking("Checking", 200_000);
    let sav = t.account("Savings", AccountKind::Asset, "savings", "USD", None);
    let (salary, food) = (t.category("Salary"), t.category("Food and groceries"));
    tx::record_income(
        t.conn(),
        &single(meta("2026-01-05"), chk, salary, usd(100_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-06"), chk, food, usd(25_000)),
    )
    .unwrap();
    tx::record_transfer(
        t.conn(),
        &tx::TransferTx {
            meta: meta("2026-01-07"),
            from_account: chk,
            to_account: sav,
            amount: usd(50_000),
        },
    )
    .unwrap();

    assert_eq!(t.balance(chk).ledger, usd(225_000));
    assert_eq!(t.balance(sav).ledger, usd(50_000));
    let nw = balances::net_worth(t.conn(), cur("USD"), END).unwrap();
    assert_eq!(nw.available_cash, usd(275_000));
    assert_eq!(nw.net_worth, usd(275_000));
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(
        (f.income, f.expenses),
        (usd(100_000), usd(25_000)),
        "transfer must not inflate income/expense"
    );
    assert_eq!(f.net_cash_flow, usd(75_000));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn scenario_b_credit_card_purchase_and_payment() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let shop = t.category("Shopping");
    tx::record_expense(
        t.conn(),
        &single(meta("2026-02-01"), card, shop, usd(10_000)),
    )
    .unwrap();
    let b = t.balance(card);
    assert_eq!(
        b.ledger,
        usd(-10_000),
        "ledger sign: liability is credit (negative)"
    );
    assert_eq!(
        b.owed,
        Some(usd(10_000)),
        "presented as an amount owed, explicitly"
    );
    tx::record_transfer(
        t.conn(),
        &tx::TransferTx {
            meta: meta("2026-02-10"),
            from_account: chk,
            to_account: card,
            amount: usd(10_000),
        },
    )
    .unwrap();
    assert_eq!(t.balance(card).owed, Some(usd(0)));
    assert_eq!(t.balance(chk).ledger, usd(90_000));
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(
        f.expenses,
        usd(10_000),
        "repayment is a transfer, not a second expense"
    );
}

#[test]
fn scenario_d_loan_payment_splits_principal_interest() {
    let mut t = setup();
    let chk = t.checking("Checking", 500_000);
    let loan = t.account(
        "Car loan",
        AccountKind::Liability,
        "vehicle_loan",
        "USD",
        Some(1_000_000),
    );
    assert_eq!(
        t.balance(loan).owed,
        Some(usd(1_000_000)),
        "opening liability recorded as owed"
    );
    tx::record_loan_payment(
        t.conn(),
        &tx::LoanPaymentTx {
            meta: meta("2026-03-01"),
            from_account: chk,
            loan_account: loan,
            principal: usd(40_000),
            interest: usd(10_000),
            fees: usd(0),
        },
    )
    .unwrap();
    assert_eq!(t.balance(chk).ledger, usd(450_000), "cash falls by $500");
    assert_eq!(
        t.balance(loan).owed,
        Some(usd(960_000)),
        "liability falls by principal only"
    );
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(f.expenses, usd(10_000), "interest is the only expense");
    assert_eq!(
        f.by_category.first().map(|c| c.name.as_str()),
        Some("Interest and fees")
    );
}

#[test]
fn scenario_h_fx_transfer_with_fee() {
    let mut t = setup();
    let usd_acct = t.checking("USD Checking", 500_000);
    let thb_acct = t.account("Bangkok Bank", AccountKind::Asset, "checking", "THB", None);
    let id = tx::record_fx_transfer(
        t.conn(),
        &tx::FxTransferTx {
            meta: meta("2026-04-01"),
            from_account: usd_acct,
            to_account: thb_acct,
            sent: usd(100_000),
            received: thb(3_542_170),
            fee: Some(usd(500)),
            rate: None,
        },
    )
    .unwrap();
    assert_eq!(t.balance(usd_acct).ledger, usd(500_000 - 100_000 - 500));
    assert_eq!(t.balance(thb_acct).ledger, thb(3_542_170));
    // every currency balances across the whole ledger and per entry
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
    assert!(balances::ledger_trial_balance(t.conn())
        .unwrap()
        .iter()
        .all(|(_, s)| *s == 0));
    // fee recorded exactly once, as an expense
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(f.expenses, usd(500));
    // effective rate preserved on the entry (3542170/100000 => 35.4217)
    let rate: String = t
        .conn()
        .query_row(
            "SELECT exchange_rate FROM journal_entries WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rate, "35.4217");
    // no rate stored => THB cannot be valued: reported, not zero/1:1
    let nw = balances::net_worth(t.conn(), cur("USD"), END).unwrap();
    assert_eq!(nw.missing_rates, vec!["THB->USD".to_string()]);
    assert_eq!(
        nw.assets,
        usd(399_500),
        "THB account excluded rather than valued at 0 or 1:1"
    );
    rates::set_rate(
        t.conn(),
        cur("USD"),
        cur("THB"),
        dec("35.4217"),
        "2026-04-01",
        "manual",
    )
    .unwrap();
    let nw = balances::net_worth(t.conn(), cur("USD"), END).unwrap();
    assert!(nw.missing_rates.is_empty());
    // 35421.70 THB / 35.4217 = 1000.00 USD (inverse rate), half-even
    assert_eq!(nw.assets, usd(399_500 + 100_000));
}

#[test]
fn fx_fee_in_destination_currency() {
    let mut t = setup();
    let u = t.checking("U", 100_000);
    let b = t.account("B", AccountKind::Asset, "checking", "THB", None);
    tx::record_fx_transfer(
        t.conn(),
        &tx::FxTransferTx {
            meta: meta("2026-04-01"),
            from_account: u,
            to_account: b,
            sent: usd(10_000),
            received: thb(350_000),
            fee: Some(thb(5_000)),
            rate: Some(dec("35.0")),
        },
    )
    .unwrap();
    assert_eq!(t.balance(b).ledger, thb(345_000));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn refund_reduces_expense_and_split_is_exact() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let (shop, food) = (t.category("Shopping"), t.category("Food and groceries"));
    let id = tx::record_expense(
        t.conn(),
        &tx::CategorizedTx {
            meta: meta("2026-05-01"),
            account_id: chk,
            splits: vec![
                Split {
                    category_id: shop,
                    amount: usd(3_333),
                    memo: "a".into(),
                },
                Split {
                    category_id: food,
                    amount: usd(6_667),
                    memo: "b".into(),
                },
            ],
        },
    )
    .unwrap();
    assert_eq!(t.balance(chk).ledger, usd(90_000));
    let page = register::register(
        t.conn(),
        &register::RegisterQuery {
            account_id: chk,
            search: None,
            from: None,
            to: None,
            status: None,
            category_id: None,
            newest_first: true,
            limit: Some(1),
            after: None,
        },
    )
    .unwrap();
    assert_eq!(page.rows[0].entry_id, id);
    assert_eq!(page.rows[0].counter, "Split (2)");
    tx::record_refund(t.conn(), &single(meta("2026-05-09"), chk, shop, usd(1_000))).unwrap();
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(f.expenses, usd(9_000), "refund offsets spending");
    assert_eq!(f.income, usd(0), "refund is not income");
}

#[test]
fn rejects_invalid_entries() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let food = t.category("Food and groceries");
    // unbalanced
    let bad = NewEntry {
        date: "2026-01-02".into(),
        posted_date: None,
        kind: EntryKind::Expense,
        payee: None,
        memo: String::new(),
        reference: String::new(),
        exchange_rate: None,
        classification: Classification::Personal,
        tags: vec![],
        postings: vec![
            NewPosting {
                account_id: chk,
                amount: usd(-100),
                memo: String::new(),
                status: Status::Pending,
            },
            NewPosting {
                account_id: food,
                amount: usd(99),
                memo: String::new(),
                status: Status::Pending,
            },
        ],
    };
    assert!(matches!(
        journal::post_entry(t.conn(), &bad),
        Err(LedgerError::Unbalanced { .. })
    ));
    // bad date, wrong currency, zero, single posting, archived, reconciled-on-create
    let mut e = bad.clone();
    e.postings[1].amount = usd(100);
    e.date = "2026-02-30".into();
    assert!(journal::post_entry(t.conn(), &e).is_err());
    e.date = "2026-02-01".into();
    e.postings[1].amount = thb(100);
    assert!(journal::post_entry(t.conn(), &e).is_err());
    e.postings[1].amount = usd(100);
    e.postings[1].status = Status::Reconciled;
    assert!(journal::post_entry(t.conn(), &e).is_err());
    e.postings[1].status = Status::Pending;
    e.postings.pop();
    assert!(journal::post_entry(t.conn(), &e).is_err());
    assert!(tx::record_expense(t.conn(), &single(meta("2026-01-02"), chk, food, usd(0))).is_err());
    assert!(tx::record_expense(t.conn(), &single(meta("2026-01-02"), chk, food, thb(5))).is_err());
    accounts::set_archived(t.conn(), chk, true).unwrap();
    assert!(tx::record_expense(t.conn(), &single(meta("2026-01-02"), chk, food, usd(5))).is_err());
    // nothing partial was written
    let n: i64 = t
        .conn()
        .query_row("SELECT count(*) FROM journal_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn edit_keeps_revision_history_and_void_reverses() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let food = t.category("Food and groceries");
    let mut m = meta("2026-06-01");
    m.payee = Some("  Corner   Shop ".into());
    m.tags = vec!["trip".into()];
    let id = tx::record_expense(t.conn(), &single(m, chk, food, usd(2_000))).unwrap();
    let edited = NewEntry {
        date: "2026-06-02".into(),
        posted_date: None,
        kind: EntryKind::Expense,
        payee: Some("corner shop".into()),
        memo: "fixed".into(),
        reference: String::new(),
        exchange_rate: None,
        classification: Classification::Business,
        tags: vec![],
        postings: vec![
            NewPosting {
                account_id: chk,
                amount: usd(-2_500),
                memo: String::new(),
                status: Status::Pending,
            },
            NewPosting {
                account_id: food,
                amount: usd(2_500),
                memo: String::new(),
                status: Status::Pending,
            },
        ],
    };
    journal::replace_entry(t.conn(), id, &edited, "typo").unwrap();
    assert_eq!(t.balance(chk).ledger, usd(97_500));
    let (n, snap): (i64, String) = t
        .conn()
        .query_row(
            "SELECT count(*), snapshot FROM transaction_revisions WHERE entry_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(n, 1);
    assert!(
        snap.contains("-2000"),
        "old amount preserved in history: {snap}"
    );
    let payees: i64 = t
        .conn()
        .query_row("SELECT count(*) FROM payees", [], |r| r.get(0))
        .unwrap();
    assert_eq!(payees, 1, "payee names normalise to one record");

    let rev = journal::void_entry(t.conn(), id, "duplicate").unwrap();
    assert_eq!(t.balance(chk).ledger, usd(100_000), "void nets to zero");
    assert!(matches!(
        journal::void_entry(t.conn(), id, "again"),
        Err(LedgerError::Protected(_))
    ));
    assert!(matches!(
        journal::replace_entry(t.conn(), id, &edited, ""),
        Err(LedgerError::Protected(_))
    ));
    assert!(matches!(
        journal::void_entry(t.conn(), rev, ""),
        Err(LedgerError::Protected(_))
    ));
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(f.expenses, usd(0));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

#[test]
fn reconciled_entries_are_protected_with_explanation() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let food = t.category("Food and groceries");
    let id =
        tx::record_expense(t.conn(), &single(meta("2026-06-01"), chk, food, usd(2_000))).unwrap();
    // simulate reconciliation (the reconciliation feature itself lands in Phase 2)
    t.conn()
        .execute(
            "UPDATE postings SET status='reconciled' WHERE entry_id=?1 AND account_id=?2",
            (id, chk),
        )
        .unwrap();
    let err = journal::void_entry(t.conn(), id, "x").unwrap_err();
    assert!(
        matches!(err, LedgerError::Protected(ref m) if m.contains("reconciled")),
        "{err}"
    );
    assert!(journal::set_posting_status(t.conn(), 1, Status::Reconciled).is_err());
    assert_eq!(t.balance(chk).reconciled, usd(-2_000));
}

#[test]
fn register_pages_with_running_balance_and_search() {
    let mut t = setup();
    let chk = t.checking("Checking", 10_000);
    let food = t.category("Food and groceries");
    for day in 1..=25 {
        let mut m = meta(&format!("2026-07-{day:02}"));
        m.payee = Some(if day % 5 == 0 {
            "Big Market".into()
        } else {
            "Deli".into()
        });
        tx::record_expense(t.conn(), &single(m, chk, food, usd(100))).unwrap();
    }
    let q = |after, newest| register::RegisterQuery {
        account_id: chk,
        search: None,
        from: None,
        to: None,
        status: None,
        category_id: None,
        newest_first: newest,
        limit: Some(10),
        after,
    };
    let p1 = register::register(t.conn(), &q(None, false)).unwrap();
    assert_eq!(p1.rows.len(), 10);
    assert_eq!(p1.rows[0].kind, EntryKind::Opening);
    assert_eq!(p1.rows[0].running_balance, usd(10_000));
    assert_eq!(p1.rows[9].running_balance, usd(10_000 - 900));
    let p2 = register::register(t.conn(), &q(p1.next.clone(), false)).unwrap();
    assert_eq!(
        p2.rows[0].running_balance,
        usd(10_000 - 1_000),
        "running balance continues across pages"
    );
    let p3 = register::register(t.conn(), &q(p2.next.clone(), false)).unwrap();
    assert_eq!(p3.rows.len(), 6);
    assert!(p3.next.is_none());
    assert_eq!(
        p3.rows.last().unwrap().running_balance,
        t.balance(chk).ledger
    );
    let newest = register::register(t.conn(), &q(None, true)).unwrap();
    assert_eq!(newest.rows[0].date, "2026-07-25");
    assert_eq!(newest.rows[0].running_balance, t.balance(chk).ledger);

    let mut sq = q(None, false);
    sq.limit = Some(100);
    sq.search = Some("big mar".into());
    assert_eq!(register::register(t.conn(), &sq).unwrap().rows.len(), 5);
    sq.search = Some("%".into());
    assert_eq!(
        register::register(t.conn(), &sq).unwrap().rows.len(),
        0,
        "LIKE wildcards are escaped"
    );
    sq.search = Some("'; DROP TABLE postings; --".into());
    assert_eq!(register::register(t.conn(), &sq).unwrap().rows.len(), 0);
}

#[test]
fn category_and_payee_merge_preserve_history() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let (shop, other) = (t.category("Shopping"), t.category("Other expenses"));
    let mut m = meta("2026-08-01");
    m.payee = Some("Amazon".into());
    let id = tx::record_expense(t.conn(), &single(m.clone(), chk, shop, usd(1_000))).unwrap();
    m.payee = Some("Amazon.com".into());
    tx::record_expense(t.conn(), &single(m, chk, shop, usd(500))).unwrap();
    assert_eq!(
        accounts::merge_categories(t.conn(), shop, other).unwrap(),
        2
    );
    let f = balances::period_flow(t.conn(), cur("USD"), ALL, END).unwrap();
    assert_eq!(f.by_category.len(), 1);
    assert_eq!(f.by_category[0].name, "Other expenses");
    assert!(
        accounts::get_account(t.conn(), shop).unwrap().is_archived,
        "merged category archived, not deleted"
    );
    let revs: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM transaction_revisions WHERE entry_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(revs, 1);
    assert!(accounts::merge_categories(t.conn(), other, other).is_err());
    let sys = accounts::system_account(t.conn(), "trading").unwrap();
    assert!(accounts::merge_categories(t.conn(), sys, other).is_err());

    let ps = accounts::list_payees(t.conn()).unwrap();
    let (a, b) = (
        ps.iter().find(|p| p.name == "Amazon").unwrap().id,
        ps.iter().find(|p| p.name == "Amazon.com").unwrap().id,
    );
    accounts::merge_payees(t.conn(), b, a).unwrap();
    assert_eq!(accounts::list_payees(t.conn()).unwrap().len(), 1);
    // typing the old alias again resolves to the surviving payee
    let mut m = meta("2026-08-03");
    m.payee = Some("amazon.com".into());
    tx::record_expense(t.conn(), &single(m, chk, other, usd(1))).unwrap();
    assert_eq!(accounts::list_payees(t.conn()).unwrap().len(), 1);
}

#[test]
fn account_validation_and_opening_balance_rules() {
    let mut t = setup();
    let mk = |name: &str, kind, subtype: &str, opening: Option<Money>| accounts::NewAccount {
        name: name.into(),
        kind,
        subtype: subtype.into(),
        currency: cur("USD"),
        institution: String::new(),
        masked_number: String::new(),
        credit_limit: None,
        interest_rate: None,
        notes: String::new(),
        icon: String::new(),
        color: String::new(),
        group_name: String::new(),
        include_in_budget: true,
        include_in_networth: true,
        opening_balance: opening,
        opening_date: Some("2026-01-01".into()),
    };
    assert!(
        accounts::create_account(t.conn(), &mk("", AccountKind::Asset, "checking", None)).is_err()
    );
    assert!(
        accounts::create_account(t.conn(), &mk("X", AccountKind::Expense, "checking", None))
            .is_err()
    );
    assert!(
        accounts::create_account(t.conn(), &mk("X", AccountKind::Asset, "credit_card", None))
            .is_err()
    );
    assert!(accounts::create_account(
        t.conn(),
        &mk("X", AccountKind::Asset, "checking", Some(thb(5)))
    )
    .is_err());
    assert!(
        accounts::create_account(
            t.conn(),
            &mk("L", AccountKind::Liability, "mortgage", Some(usd(-5)))
        )
        .is_err(),
        "owed is entered positive"
    );
    accounts::create_account(t.conn(), &mk("Dup", AccountKind::Asset, "checking", None)).unwrap();
    assert!(
        accounts::create_account(t.conn(), &mk("dup", AccountKind::Asset, "checking", None))
            .is_err(),
        "names unique case-insensitively"
    );
    // failed creation left no half-made account
    let n: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM accounts WHERE name IN ('', 'X', 'L')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    // opening balance is a ledger entry, and an overdrawn asset is representable
    let od = accounts::create_account(
        t.conn(),
        &mk(
            "Overdrawn",
            AccountKind::Asset,
            "checking",
            Some(usd(-1_000)),
        ),
    )
    .unwrap();
    assert_eq!(t.balance(od).ledger, usd(-1_000));
    let n: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind='opening'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn monthly_series_and_savings_rate() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let (salary, food) = (t.category("Salary"), t.category("Food and groceries"));
    tx::record_income(
        t.conn(),
        &single(meta("2026-01-15"), chk, salary, usd(200_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-20"), chk, food, usd(50_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-02-02"), chk, food, usd(10_000)),
    )
    .unwrap();
    let f = balances::period_flow(t.conn(), cur("USD"), "2026-01-01", "2026-01-31").unwrap();
    assert_eq!(f.savings_rate_pct, Some(dec("75")));
    let s = balances::monthly_series(t.conn(), cur("USD"), "2026-02-10", 3).unwrap();
    assert_eq!(
        s.iter().map(|m| m.month.as_str()).collect::<Vec<_>>(),
        ["2025-12", "2026-01", "2026-02"]
    );
    assert_eq!(s[1].net_worth, Some(usd(150_000)));
    assert_eq!(s[2].net_worth, Some(usd(140_000)));
    assert_eq!(s[2].expenses, usd(10_000));
    // no income => no savings rate (not a divide-by-zero)
    let f = balances::period_flow(t.conn(), cur("USD"), "2026-02-01", "2026-02-28").unwrap();
    assert!(f.savings_rate_pct.is_none());
    let _ = RoundingPolicy::HalfEven;
}

#[test]
fn scenario_g_backup_restore_preserves_everything() {
    use database::{preview_backup, restore_backup, Passphrase, Vault};
    let mut t = setup();
    let chk = t.checking("Checking", 200_000);
    let thb_acct = t.account("Thai", AccountKind::Asset, "checking", "THB", None);
    let (salary, food) = (t.category("Salary"), t.category("Food and groceries"));
    tx::record_income(
        t.conn(),
        &single(meta("2026-01-05"), chk, salary, usd(100_000)),
    )
    .unwrap();
    tx::record_expense(
        t.conn(),
        &single(meta("2026-01-06"), chk, food, usd(25_000)),
    )
    .unwrap();
    tx::record_fx_transfer(
        t.conn(),
        &tx::FxTransferTx {
            meta: meta("2026-01-07"),
            from_account: chk,
            to_account: thb_acct,
            sent: usd(10_000),
            received: thb(354_217),
            fee: None,
            rate: None,
        },
    )
    .unwrap();
    rates::set_rate(
        t.conn(),
        cur("USD"),
        cur("THB"),
        dec("35.4217"),
        "2026-01-07",
        "manual",
    )
    .unwrap();

    let snap = |c: &rusqlite::Connection| {
        (
            balances::account_balances(c, None)
                .unwrap()
                .iter()
                .map(|b| (b.account_id, b.ledger.minor()))
                .collect::<Vec<_>>(),
            balances::period_flow(c, cur("USD"), ALL, END)
                .unwrap()
                .by_category
                .iter()
                .map(|x| (x.name.clone(), x.amount.minor()))
                .collect::<Vec<_>>(),
            balances::net_worth(c, cur("USD"), END).unwrap().net_worth,
            accounts::list_accounts(
                c,
                &[
                    AccountKind::Income,
                    AccountKind::Expense,
                    AccountKind::Asset,
                ],
                true,
            )
            .unwrap()
            .len(),
        )
    };
    let before = snap(t.conn());
    let pass = Passphrase::new("correct horse battery").unwrap();
    let archive = t._dir.path().join("b.lfbackup");
    t.v.create_backup(&archive).unwrap();
    let pv = preview_backup(&archive, &pass).unwrap();
    assert_eq!(pv.entry_count, 4);
    let dest = t._dir.path().join("restored.lfvault");
    restore_backup(&archive, &pass, &dest, false).unwrap();
    let restored = Vault::open(&dest, &pass).unwrap();
    assert_eq!(snap(restored.conn()), before);
    restored.integrity_check().unwrap();
    assert!(journal::verify_balanced(restored.conn())
        .unwrap()
        .is_empty());
}

#[test]
fn demo_seed_is_balanced_and_deterministic() {
    let run = || {
        let mut t = setup();
        ledger::demo::seed_demo(t.conn()).unwrap();
        assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
        let n: i64 = t
            .conn()
            .query_row("SELECT count(*) FROM journal_entries", [], |r| r.get(0))
            .unwrap();
        let nw = balances::net_worth(t.conn(), cur("USD"), "2026-12-31").unwrap();
        assert!(nw.missing_rates.is_empty(), "demo sets USD/THB rates");
        (n, nw.net_worth.minor())
    };
    let (a, b) = (run(), run());
    assert_eq!(a, b, "seed must be deterministic");
    assert!(a.0 > 200, "{a:?}");
}

#[test]
fn update_via_builders_keeps_history() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let (food, shop) = (t.category("Food and groceries"), t.category("Shopping"));
    let id =
        tx::record_expense(t.conn(), &single(meta("2026-06-01"), chk, food, usd(2_000))).unwrap();
    tx::update_categorized(
        t.conn(),
        id,
        &single(meta("2026-06-01"), chk, shop, usd(3_000)),
        EntryKind::Expense,
        "recategorised",
    )
    .unwrap();
    assert_eq!(t.balance(chk).ledger, usd(97_000));
    let d = journal::get_entry(t.conn(), id).unwrap();
    assert_eq!((d.revision, d.postings.len()), (2, 2));
    assert!(tx::update_categorized(
        t.conn(),
        id,
        &single(meta("2026-06-01"), chk, shop, usd(1)),
        EntryKind::Transfer,
        ""
    )
    .is_err());
}

#[test]
fn demo_planning_seed_is_coherent_and_idempotent() {
    let mut t = setup();
    ledger::demo::seed_demo(t.conn()).unwrap();
    ledger::demo::seed_demo_planning(t.conn(), "2026-12-07").unwrap();
    ledger::demo::seed_demo_planning(t.conn(), "2026-12-07").unwrap(); // second call is a no-op
    assert_eq!(budget::list_budgets(t.conn(), true).unwrap().len(), 1);
    let b = budget::list_budgets(t.conn(), true).unwrap()[0].id;
    let p = budget::planner(t.conn(), b, "2026-12", "2026-12-07").unwrap();
    assert!(p
        .rows
        .iter()
        .any(|r| r.name == "Housing" && r.planned.minor() == 145_000));
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
    let goals = goals::list_progress(t.conn(), "2026-12-07").unwrap();
    assert_eq!(goals.len(), 2);
    assert!(goals.iter().all(|g| g.over_allocated_accounts.is_empty()));
    let subs = recurring::subscriptions(t.conn(), cur("USD"), "2026-12-07").unwrap();
    assert!(subs.rows.len() >= 4 && subs.monthly_total.minor() > 0);
    let occ = recurring::occurrences(t.conn(), "2026-12-01", "2027-01-31", "2026-12-07").unwrap();
    assert!(occ.iter().any(|o| o.name == "Rent"));
    let acct = ledger::accounts::list_accounts(t.conn(), &[AccountKind::Asset], false)
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Everyday Checking")
        .unwrap()
        .id;
    assert_eq!(reconcile::history(t.conn(), acct).unwrap().len(), 1);
    assert!(t.balance(acct).reconciled.minor() != 0);
}
