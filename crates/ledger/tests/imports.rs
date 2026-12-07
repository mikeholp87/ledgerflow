#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Phase 3: statement import, de-duplication, transfer matching, rollback, rules.
//! All fixtures are synthetic.
mod common;
use common::*;
use finance_core::Currency;
use importers::{csv_inspect, parse_csv, parse_ofx, parse_qif, AmountStyle, DateFormat, Format};
use ledger::import::{self, Decision, StageOptions};
use ledger::rules::{self, Actions, Condition, Field, Op, RuleInput};
use ledger::*;

fn ofx(cur: &str, lines: &[(&str, &str, &str, &str)]) -> String {
    let mut s = format!(
        "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>{cur}\n<BANKACCTFROM><BANKID>1<ACCTID>99887766<ACCTTYPE>CHECKING</BANKACCTFROM>\n<BANKTRANLIST>\n"
    );
    for (date, amt, id, name) in lines {
        s += &format!(
            "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>{date}<TRNAMT>{amt}<FITID>{id}<NAME>{name}</STMTTRN>\n"
        );
    }
    s + "</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n"
}

fn stage_ofx(t: &mut T, acct: i64, text: &str) -> import::StageResult {
    let st = parse_ofx(text.as_bytes(), Format::Ofx).unwrap().remove(0);
    import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: acct,
            file_name: "t.ofx".into(),
            file_sha256: import::sha256_hex(text.as_bytes()),
        },
    )
    .unwrap()
}

fn stage_csv(t: &mut T, acct: i64, text: &str) -> import::StageResult {
    let p = csv_inspect(text.as_bytes(), None).unwrap();
    let st = parse_csv(text.as_bytes(), &p.suggested, cur("USD")).unwrap();
    import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: acct,
            file_name: "t.csv".into(),
            file_sha256: import::sha256_hex(text.as_bytes()),
        },
    )
    .unwrap()
}

fn rows(t: &mut T, batch: i64) -> Vec<import::ImportRow> {
    import::list_rows(t.conn(), batch, None, 0, 500).unwrap()
}

fn entry_count(t: &mut T) -> i64 {
    t.conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind IN ('income','expense','refund','transfer')",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn assert_ledger_sound(t: &mut T) {
    assert!(journal::verify_balanced(t.conn()).unwrap().is_empty());
}

// ---- Scenario E -------------------------------------------------------------

#[test]
fn scenario_e_same_ofx_twice_posts_no_duplicates() {
    let mut t = setup();
    let a = t.checking("Checking", 100_000);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "T1", "COFFEE"),
            ("20240306", "-20.00", "T2", "GROCER"),
            ("20240307", "1500.00", "T3", "PAYROLL"),
        ],
    );
    let b1 = stage_ofx(&mut t, a, &f);
    assert!(b1.same_file_committed_at.is_none());
    let r = import::commit(t.conn(), b1.batch_id).unwrap();
    assert_eq!((r.imported, r.skipped), (3, 0));
    let bal = t.balance(a).ledger.minor();
    assert_eq!(bal, 100_000 - 450 - 2000 + 150_000);
    let n = entry_count(&mut t);

    let b2 = stage_ofx(&mut t, a, &f);
    assert!(
        b2.same_file_committed_at.is_some(),
        "same file is called out"
    );
    let rs = rows(&mut t, b2.batch_id);
    assert!(rs
        .iter()
        .all(|r| r.status == "duplicate" && r.decision == Decision::Skip));
    let r2 = import::commit(t.conn(), b2.batch_id).unwrap();
    assert_eq!((r2.imported, r2.skipped), (0, 3));
    assert_eq!(entry_count(&mut t), n);
    assert_eq!(t.balance(a).ledger.minor(), bal);
    assert_ledger_sound(&mut t);
}

#[test]
fn forcing_an_already_imported_id_is_refused() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let f = ofx("USD", &[("20240305", "-4.50", "T1", "COFFEE")]);
    let b1 = stage_ofx(&mut t, a, &f);
    import::commit(t.conn(), b1.batch_id).unwrap();
    let b2 = stage_ofx(&mut t, a, &f);
    let id = rows(&mut t, b2.batch_id)[0].id;
    let e = import::set_decision(t.conn(), b2.batch_id, &[id], Decision::Import).unwrap_err();
    assert!(e.to_string().contains("already in the ledger"), "{e}");
}

// ---- Scenario F -------------------------------------------------------------

#[test]
fn scenario_f_identical_purchases_with_different_ids_are_both_kept() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "A-1", "COFFEE SHOP"),
            ("20240305", "-4.50", "A-2", "COFFEE SHOP"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    let rs = rows(&mut t, b.batch_id);
    assert!(
        rs.iter().all(|r| r.status == "new"),
        "{:?}",
        rs.iter().map(|r| &r.status).collect::<Vec<_>>()
    );
    let r = import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!(r.imported, 2);
    assert_eq!(t.balance(a).ledger.minor(), -900);
    // and importing the file again still adds nothing
    let b2 = stage_ofx(&mut t, a, &f);
    assert!(rows(&mut t, b2.batch_id)
        .iter()
        .all(|r| r.status == "duplicate"));
}

#[test]
fn identical_lines_without_ids_are_counted_not_collapsed() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let two = "Date,Description,Amount\n2024-03-05,COFFEE,-4.50\n2024-03-05,COFFEE,-4.50\n";
    let b1 = stage_csv(&mut t, a, two);
    assert_eq!(
        import::commit(t.conn(), b1.batch_id).unwrap().imported,
        2,
        "both coffees are real"
    );
    assert_eq!(t.balance(a).ledger.minor(), -900);
    let b2 = stage_csv(&mut t, a, two);
    assert_eq!(
        import::commit(t.conn(), b2.batch_id).unwrap().imported,
        0,
        "re-import skips both"
    );
    // A later export containing a third identical line only adds one.
    let three = "Date,Description,Amount\n2024-03-05,COFFEE,-4.50\n2024-03-05,COFFEE,-4.50\n2024-03-05,COFFEE,-4.50\n";
    let b3 = stage_csv(&mut t, a, three);
    let rs = rows(&mut t, b3.batch_id);
    assert_eq!(rs.iter().filter(|r| r.status == "new").count(), 1);
    assert_eq!(rs.iter().filter(|r| r.status == "duplicate").count(), 2);
    import::commit(t.conn(), b3.batch_id).unwrap();
    assert_eq!(t.balance(a).ledger.minor(), -1350);
}

#[test]
fn same_id_with_different_amount_is_a_conflict_not_a_silent_drop() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "X", "A"),
            ("20240305", "-9.99", "X", "A"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    let rs = rows(&mut t, b.batch_id);
    assert_eq!(rs[0].status, "new");
    assert_eq!(rs[1].status, "conflict");
    assert_eq!(rs[1].decision, Decision::Skip);
    assert_eq!(
        import::get_batch(t.conn(), b.batch_id)
            .unwrap()
            .counts
            .conflict,
        1
    );
}

// ---- matching existing entries ---------------------------------------------

#[test]
fn statement_line_matches_a_manual_entry_instead_of_duplicating_it() {
    let mut t = setup();
    let a = t.checking("Checking", 10_000);
    let food = t.category("Food and groceries");
    tx::record_expense(t.conn(), &single(meta("2024-03-05"), a, food, usd(450))).unwrap();
    let n = entry_count(&mut t);
    let f = ofx("USD", &[("20240306", "-4.50", "B1", "COFFEE SHOP")]);
    let b = stage_ofx(&mut t, a, &f);
    let r = &rows(&mut t, b.batch_id)[0];
    assert_eq!(r.status, "possible_duplicate");
    assert_eq!(r.decision, Decision::Match, "default links, never drops");
    assert!(r.matched.is_some());
    let res = import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!((res.matched, res.imported), (1, 0));
    assert_eq!(entry_count(&mut t), n, "no second entry");
    assert_eq!(t.balance(a).ledger.minor(), 10_000 - 450);
    assert_eq!(
        t.balance(a).cleared.minor(),
        10_000 - 450,
        "matched entry is now cleared"
    );
    // Importing that file again: the id is now linked, so it is a clean duplicate.
    let b2 = stage_ofx(&mut t, a, &f);
    assert_eq!(rows(&mut t, b2.batch_id)[0].status, "duplicate");
    // Rolling back un-links and restores the pending status; the entry stays.
    import::rollback(t.conn(), b.batch_id, "wrong file").unwrap();
    assert_eq!(entry_count(&mut t), n);
    assert_eq!(t.balance(a).cleared.minor(), 10_000);
}

#[test]
fn a_manual_entry_can_be_matched_by_only_one_line() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let food = t.category("Food and groceries");
    tx::record_expense(t.conn(), &single(meta("2024-03-05"), a, food, usd(450))).unwrap();
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "C1", "COFFEE"),
            ("20240305", "-4.50", "C2", "COFFEE"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    let rs = rows(&mut t, b.batch_id);
    assert_eq!(rs[0].status, "possible_duplicate");
    assert_eq!(
        rs[1].status, "new",
        "the second real coffee is not swallowed"
    );
    import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!(t.balance(a).ledger.minor(), -900);
}

// ---- transfer matching ------------------------------------------------------

#[test]
fn card_payment_is_matched_as_a_transfer_not_income_and_expense() {
    let mut t = setup();
    let chk = t.checking("Checking", 100_000);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    // 1) bank statement: the card payment arrives as an uncategorised expense
    let b1 = stage_ofx(
        &mut t,
        chk,
        &ofx("USD", &[("20240310", "-500.00", "P1", "CARD PAYMENT")]),
    );
    import::commit(t.conn(), b1.batch_id).unwrap();
    // 2) card statement: the same payment, opposite side
    let b2 = stage_ofx(
        &mut t,
        card,
        &ofx("USD", &[("20240311", "500.00", "Q1", "PAYMENT THANK YOU")]),
    );
    let r = &rows(&mut t, b2.batch_id)[0];
    assert_eq!(r.status, "transfer_candidate");
    assert_eq!(
        r.decision,
        Decision::Import,
        "never converts without being asked"
    );
    import::set_decision(t.conn(), b2.batch_id, &[r.id], Decision::Transfer).unwrap();
    let before = entry_count(&mut t);
    let res = import::commit(t.conn(), b2.batch_id).unwrap();
    assert_eq!((res.transferred, res.imported), (1, 0));
    assert_eq!(
        entry_count(&mut t),
        before,
        "converted in place, no extra entry"
    );
    assert_eq!(t.balance(chk).ledger.minor(), 100_000 - 50_000);
    assert_eq!(
        t.balance(card).ledger.minor(),
        50_000,
        "card debt reduced by the payment"
    );
    let kind: String = t
        .conn()
        .query_row("SELECT kind FROM journal_entries WHERE id = (SELECT entry_id FROM import_rows WHERE batch_id = ?1)", [b2.batch_id], |r| r.get(0))
        .unwrap();
    assert_eq!(kind, "transfer");
    let unc: i64 = t
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(amount_minor),0) FROM postings p JOIN accounts a ON a.id = p.account_id WHERE a.subtype = 'uncategorized'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unc, 0, "nothing is left counted as spending");
    assert_ledger_sound(&mut t);

    // Rolling the card import back restores the original uncategorised expense.
    import::rollback(t.conn(), b2.batch_id, "test").unwrap();
    let kind: String = t
        .conn()
        .query_row("SELECT kind FROM journal_entries WHERE id = (SELECT entry_id FROM import_rows WHERE batch_id = ?1)", [b1.batch_id], |r| r.get(0))
        .unwrap();
    assert_eq!(kind, "expense");
    assert_eq!(t.balance(card).ledger.minor(), 0);
    assert_ledger_sound(&mut t);
}

#[test]
fn rolling_back_the_first_import_is_blocked_while_a_later_one_depends_on_it() {
    let mut t = setup();
    let chk = t.checking("Checking", 0);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let b1 = stage_ofx(
        &mut t,
        chk,
        &ofx("USD", &[("20240310", "-50.00", "P1", "PAY")]),
    );
    import::commit(t.conn(), b1.batch_id).unwrap();
    let b2 = stage_ofx(
        &mut t,
        card,
        &ofx("USD", &[("20240310", "50.00", "Q1", "PAY")]),
    );
    let id = rows(&mut t, b2.batch_id)[0].id;
    import::set_decision(t.conn(), b2.batch_id, &[id], Decision::Transfer).unwrap();
    import::commit(t.conn(), b2.batch_id).unwrap();
    let e = import::rollback(t.conn(), b1.batch_id, "oops").unwrap_err();
    assert!(e.to_string().contains("roll that import back first"), "{e}");
    assert_eq!(t.balance(chk).ledger.minor(), -5000, "nothing changed");
}

// ---- rollback ---------------------------------------------------------------

#[test]
fn rollback_voids_with_reversals_and_allows_a_clean_reimport() {
    let mut t = setup();
    let a = t.checking("Checking", 50_000);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "R1", "A"),
            ("20240306", "-5.00", "R2", "B"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    import::commit(t.conn(), b.batch_id).unwrap();
    assert!(
        import::rollback(t.conn(), b.batch_id, "  ").is_err(),
        "needs a reason"
    );
    let res = import::rollback(t.conn(), b.batch_id, "imported the wrong account").unwrap();
    assert_eq!(res.voided, 2);
    assert_eq!(t.balance(a).ledger.minor(), 50_000);
    let reversals: i64 = t
        .conn()
        .query_row(
            "SELECT count(*) FROM journal_entries WHERE kind = 'reversal'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reversals, 2, "history kept, nothing deleted");
    assert!(
        import::rollback(t.conn(), b.batch_id, "again").is_err(),
        "only once"
    );
    assert_eq!(
        import::get_batch(t.conn(), b.batch_id).unwrap().status,
        "rolled_back"
    );
    // ids are free again
    let b2 = stage_ofx(&mut t, a, &f);
    assert!(rows(&mut t, b2.batch_id).iter().all(|r| r.status == "new"));
    import::commit(t.conn(), b2.batch_id).unwrap();
    assert_eq!(t.balance(a).ledger.minor(), 50_000 - 450 - 500);
    assert_ledger_sound(&mut t);
}

#[test]
fn commit_is_atomic_and_a_stale_batch_is_refused() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-1.00", "S1", "A"),
            ("20240306", "-2.00", "S2", "B"),
        ],
    );
    let b1 = stage_ofx(&mut t, a, &f);
    let b2 = stage_ofx(&mut t, a, &f); // staged before b1 is committed
    import::commit(t.conn(), b1.batch_id).unwrap();
    let e = import::commit(t.conn(), b2.batch_id).unwrap_err();
    assert!(e.to_string().contains("stage the file again"), "{e}");
    assert_eq!(t.balance(a).ledger.minor(), -300, "no partial write");
    assert_eq!(
        import::get_batch(t.conn(), b2.batch_id).unwrap().status,
        "staged"
    );
    import::discard(t.conn(), b2.batch_id).unwrap();
    assert!(import::commit(t.conn(), b2.batch_id).is_err());
}

#[test]
fn reconciled_entries_block_rollback_and_change_nothing() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let f = ofx(
        "USD",
        &[
            ("20240305", "-1.00", "Z1", "A"),
            ("20240306", "-2.00", "Z2", "B"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    import::commit(t.conn(), b.batch_id).unwrap();
    // simulate a completed reconciliation of the second entry
    t.conn()
        .execute(
            "UPDATE postings SET status = 'reconciled' WHERE account_id = ?1 AND amount_minor = -200",
            [a],
        )
        .unwrap();
    let e = import::rollback(t.conn(), b.batch_id, "nope").unwrap_err();
    assert!(e.to_string().contains("reconcil"), "{e}");
    assert_eq!(t.balance(a).ledger.minor(), -300, "all-or-nothing");
    assert_eq!(
        import::get_batch(t.conn(), b.batch_id).unwrap().status,
        "committed"
    );
}

// ---- currency ---------------------------------------------------------------

#[test]
fn statement_in_another_currency_is_refused_and_mixed_csv_lines_are_held() {
    let mut t = setup();
    let usd_acct = t.checking("Checking", 0);
    let st = parse_ofx(
        ofx("EUR", &[("20240305", "-4.50", "E1", "A")]).as_bytes(),
        Format::Ofx,
    )
    .unwrap()
    .remove(0);
    let e = import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: usd_acct,
            file_name: "e.ofx".into(),
            file_sha256: "x".into(),
        },
    )
    .unwrap_err();
    assert!(e.to_string().contains("EUR"), "{e}");

    let csv =
        "Date,Description,Amount,Currency\n2024-03-05,Shop,-5.00,USD\n2024-03-06,Cafe,-3.00,EUR\n";
    let b = stage_csv(&mut t, usd_acct, csv);
    let rs = rows(&mut t, b.batch_id);
    assert_eq!(rs[1].status, "wrong_currency");
    assert!(import::set_decision(t.conn(), b.batch_id, &[rs[1].id], Decision::Import).is_err());
    assert_eq!(import::commit(t.conn(), b.batch_id).unwrap().imported, 1);
    // The EUR line can go to a EUR account via the same file.
    let eur = t.account("Euro", AccountKind::Asset, "checking", "EUR", Some(0));
    let st = parse_csv(
        csv.as_bytes(),
        &csv_inspect(csv.as_bytes(), None).unwrap().suggested,
        Currency::new("EUR").unwrap(),
    )
    .unwrap();
    let b2 = import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: eur,
            file_name: "t.csv".into(),
            file_sha256: "y".into(),
        },
    )
    .unwrap();
    let rs2 = rows(&mut t, b2.batch_id);
    assert_eq!(
        rs2[0].status, "wrong_currency",
        "USD line is held back in the EUR account"
    );
    assert_eq!(rs2[1].status, "new");
}

// ---- rules ------------------------------------------------------------------

fn cond(f: Field, o: Op, v: &str) -> Condition {
    Condition {
        field: f,
        op: o,
        value: v.into(),
    }
}

#[test]
fn rules_categorise_rename_tag_and_mark_transfers_during_staging() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let card = t.account("Card", AccountKind::Liability, "credit_card", "USD", None);
    let food = t.category("Food and groceries");
    let shop = t.category("Shopping");
    rules::create_rule(
        t.conn(),
        &RuleInput {
            name: "Coffee".into(),
            priority: 10,
            enabled: true,
            conditions: vec![cond(Field::Payee, Op::Contains, "coffee")],
            actions: Actions {
                set_category: Some(food),
                set_payee: Some("Corner Coffee".into()),
                add_tags: vec!["daily".into()],
                ..Default::default()
            },
        },
    )
    .unwrap();
    rules::create_rule(
        t.conn(),
        &RuleInput {
            name: "Anything big".into(),
            priority: 20,
            enabled: true,
            conditions: vec![
                cond(Field::Amount, Op::Gte, "100"),
                cond(Field::Direction, Op::Is, "out"),
            ],
            actions: Actions {
                set_category: Some(shop),
                ..Default::default()
            },
        },
    )
    .unwrap();
    rules::create_rule(
        t.conn(),
        &RuleInput {
            name: "Card payment".into(),
            priority: 30,
            enabled: true,
            conditions: vec![cond(Field::Payee, Op::Regex, "^card\\s+payment")],
            actions: Actions {
                transfer_account: Some(card),
                ..Default::default()
            },
        },
    )
    .unwrap();
    let f = ofx(
        "USD",
        &[
            ("20240305", "-4.50", "K1", "BIG COFFEE #12"),
            ("20240306", "-250.00", "K2", "SOMETHING"),
            ("20240307", "-90.00", "K3", "CARD PAYMENT 0307"),
            ("20240308", "-9.00", "K4", "UNKNOWN"),
        ],
    );
    let b = stage_ofx(&mut t, a, &f);
    let rs = rows(&mut t, b.batch_id);
    assert_eq!(rs[0].category_id, Some(food));
    assert_eq!(rs[0].final_payee, "Corner Coffee");
    assert_eq!(rs[0].tags, vec!["daily".to_string()]);
    assert_eq!(
        rs[1].category_id,
        Some(shop),
        "first matching rule per field; amount rule applies"
    );
    assert_eq!(rs[2].transfer_account_id, Some(card));
    assert_eq!(rs[3].category_id, None);
    import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!(
        t.balance(card).ledger.minor(),
        9_000,
        "rule-made transfer reduces the card debt"
    );
    let cat_total: i64 = t
        .conn()
        .query_row(
            "SELECT SUM(amount_minor) FROM postings WHERE account_id = ?1",
            [food],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cat_total, 450);
    assert_ledger_sound(&mut t);
}

#[test]
fn rule_validation_rejects_unsafe_or_empty_rules() {
    let mut t = setup();
    let food = t.category("Food and groceries");
    let base = |c: Vec<Condition>, a: Actions| RuleInput {
        name: "r".into(),
        priority: 1,
        enabled: true,
        conditions: c,
        actions: a,
    };
    let act = Actions {
        set_category: Some(food),
        ..Default::default()
    };
    assert!(
        rules::create_rule(t.conn(), &base(vec![], act.clone())).is_err(),
        "no conditions"
    );
    assert!(
        rules::create_rule(
            t.conn(),
            &base(
                vec![cond(Field::Payee, Op::Contains, "x")],
                Actions::default()
            )
        )
        .is_err(),
        "no actions"
    );
    assert!(
        rules::create_rule(
            t.conn(),
            &base(vec![cond(Field::Payee, Op::Regex, "(")], act.clone())
        )
        .is_err(),
        "bad regex"
    );
    assert!(
        rules::create_rule(
            t.conn(),
            &base(
                vec![cond(Field::Payee, Op::Regex, &"a".repeat(300))],
                act.clone()
            )
        )
        .is_err(),
        "pattern too long"
    );
    assert!(rules::create_rule(
        t.conn(),
        &base(vec![cond(Field::Amount, Op::Gt, "abc")], act.clone())
    )
    .is_err());
    assert!(
        rules::create_rule(
            t.conn(),
            &base(vec![cond(Field::Payee, Op::Gt, "1")], act.clone())
        )
        .is_err(),
        "op/field mismatch"
    );
    let a = t.account("A", AccountKind::Asset, "checking", "USD", None);
    assert!(
        rules::create_rule(
            t.conn(),
            &base(
                vec![cond(Field::Payee, Op::Contains, "x")],
                Actions {
                    set_category: Some(a),
                    ..Default::default()
                }
            )
        )
        .is_err(),
        "account is not a category"
    );
    // catastrophic-backtracking pattern is accepted but cannot hang (linear-time engine)
    rules::create_rule(
        t.conn(),
        &base(vec![cond(Field::Payee, Op::Regex, "(a+)+$")], act),
    )
    .unwrap();
    let hit = rules::test_rules(
        t.conn(),
        &format!("{}!", "a".repeat(50_000)),
        "",
        usd(-100),
        a,
    )
    .unwrap();
    assert!(hit.rule_ids.is_empty());
}

// ---- QIF --------------------------------------------------------------------

#[test]
fn qif_import_with_split_and_transfer_hint() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let _sav = t.account("Savings", AccountKind::Asset, "savings", "USD", None);
    let q = "!Type:Bank\nD3/ 7'24\nT-30.00\nPStore\nSFood and groceries\n$-20.00\nSShopping\n$-10.00\n^\nD03/08/2024\nT-100.00\nPMove\nL[Savings]\n^\n";
    let st = parse_qif(q.as_bytes(), cur("USD"), DateFormat::Mdy, AmountStyle::Dot).unwrap();
    let b = import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: a,
            file_name: "x.qif".into(),
            file_sha256: import::sha256_hex(q.as_bytes()),
        },
    )
    .unwrap();
    let rs = rows(&mut t, b.batch_id);
    assert_eq!(rs[0].split_count, 2);
    assert!(rs[1].transfer_account_id.is_some());
    import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!(t.balance(a).ledger.minor(), -13_000);
    let food = t.category("Food and groceries");
    let n: i64 = t
        .conn()
        .query_row(
            "SELECT SUM(amount_minor) FROM postings WHERE account_id = ?1",
            [food],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 2000);
    // no id in QIF: re-importing is caught by fingerprint
    let b2 = import::stage(
        t.conn(),
        &st,
        &StageOptions {
            account_id: a,
            file_name: "x.qif".into(),
            file_sha256: "z".into(),
        },
    )
    .unwrap();
    assert!(rows(&mut t, b2.batch_id)
        .iter()
        .all(|r| r.status == "duplicate"));
    assert_ledger_sound(&mut t);
}

// ---- editing a staged batch --------------------------------------------------

#[test]
fn staged_edits_are_validated_and_commit_uses_them() {
    let mut t = setup();
    let a = t.checking("Checking", 0);
    let food = t.category("Food and groceries");
    let salary = t.category("Salary");
    let b = stage_ofx(
        &mut t,
        a,
        &ofx(
            "USD",
            &[
                ("20240305", "-4.50", "M1", "X"),
                ("20240306", "10.00", "M2", "Y"),
            ],
        ),
    );
    let rs = rows(&mut t, b.batch_id);
    let f = |cat| import::RowFields {
        payee: "Renamed".into(),
        category_id: cat,
        transfer_account_id: None,
        tags: vec!["t1".into()],
        classification: Classification::Business,
    };
    assert!(
        import::set_row_fields(t.conn(), b.batch_id, rs[0].id, &f(Some(salary))).is_err(),
        "income category on money out"
    );
    assert!(
        import::set_row_fields(t.conn(), b.batch_id, rs[1].id, &f(Some(food))).is_err(),
        "expense category on money in"
    );
    import::set_row_fields(t.conn(), b.batch_id, rs[0].id, &f(Some(food))).unwrap();
    import::set_category_bulk(t.conn(), b.batch_id, &[rs[1].id], Some(salary)).unwrap();
    import::set_decision(t.conn(), b.batch_id, &[rs[1].id], Decision::Skip).unwrap();
    let r = import::commit(t.conn(), b.batch_id).unwrap();
    assert_eq!((r.imported, r.skipped), (1, 1));
    let eid: i64 = t
        .conn()
        .query_row(
            "SELECT entry_id FROM import_rows WHERE id = ?1",
            [rs[0].id],
            |r| r.get(0),
        )
        .unwrap();
    let d = journal::get_entry(t.conn(), eid).unwrap();
    assert_eq!(d.payee.as_deref(), Some("Renamed"));
    assert_eq!(d.classification, "business");
    assert_eq!(d.tags, vec!["t1".to_string()]);
    assert!(
        d.postings
            .iter()
            .all(|p| p.status != Status::Pending || p.account_id == food),
        "bank side is cleared"
    );
    assert!(
        import::commit(t.conn(), b.batch_id).is_err(),
        "cannot commit twice"
    );
}

#[test]
fn profiles_roundtrip() {
    let mut t = setup();
    let p = csv_inspect(b"Date,Description,Amount\n2024-03-05,A,-1.00\n", None).unwrap();
    let id = import::save_profile(t.conn(), "My bank", &p.suggested).unwrap();
    let id2 = import::save_profile(t.conn(), "my bank", &p.suggested).unwrap();
    assert_eq!(id, id2, "names are case-insensitive");
    assert_eq!(import::list_profiles(t.conn()).unwrap().len(), 1);
    import::delete_profile(t.conn(), id).unwrap();
    assert!(import::list_profiles(t.conn()).unwrap().is_empty());
}

// ---- export -------------------------------------------------------------------

#[test]
fn xlsx_export_is_a_valid_zip_container() {
    let mut t = setup();
    let a = t.checking("Checking", 10_000);
    let food = t.category("Food and groceries");
    let mut m = meta("2024-03-05");
    m.payee = Some("=HYPERLINK(\"http://x\")".into());
    tx::record_expense(t.conn(), &single(m, a, food, usd(450))).unwrap();
    let req = reports::ReportRequest {
        kind: "spending_by_payee".into(),
        from: "2024-03-01".into(),
        to: "2024-03-31".into(),
        filters: Default::default(),
        budget_id: None,
        period_key: None,
    };
    let rep = reports::run(t.conn(), &req, cur("USD")).unwrap();
    let bytes = xlsx::to_xlsx(&rep).unwrap();
    assert_eq!(&bytes[..2], b"PK");
    assert!(bytes.len() > 1000);
}
