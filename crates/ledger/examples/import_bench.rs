//! Benchmark: parse, stage, commit and re-stage (de-duplicate) an N-line synthetic OFX statement,
//! onto an account that already holds N manual entries (so fuzzy matching has work to do).
//! Usage: cargo run --release -p ledger --example import_bench -- 20000
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use database::{Passphrase, Vault, WorkspaceInit};
use finance_core::{Currency, Money};
use importers::{parse_ofx, Format};
use ledger::import::{self, StageOptions};
use ledger::{accounts::*, tx, *};
use std::time::Instant;

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20_000);
    let dir = tempfile::tempdir().unwrap();
    let usd = Currency::new("USD").unwrap();
    let mut v = Vault::create(
        &dir.path().join("b.lfvault"),
        &Passphrase::new("benchmark passphrase").unwrap(),
        &WorkspaceInit {
            name: "bench".into(),
            reporting_currency: usd,
            country: "US".into(),
            date_format: "YYYY-MM-DD".into(),
            fiscal_year_start_month: 1,
            budgeting_method: "category".into(),
            is_demo: true,
        },
    )
    .unwrap();
    init_chart(v.conn_mut()).unwrap();
    let acct = create_account(
        v.conn_mut(),
        &NewAccount {
            name: "Checking".into(),
            kind: AccountKind::Asset,
            subtype: "checking".into(),
            currency: usd,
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
            opening_balance: None,
            opening_date: None,
        },
    )
    .unwrap();
    let cat: i64 = v
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE name = 'Food and groceries'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // N manual entries on distinct amounts so only some statement lines fuzzy-match them
    let t0 = Instant::now();
    for i in 0..n {
        let day = 1 + (i % 28);
        let m = Meta {
            date: format!("2024-{:02}-{:02}", 1 + (i / 28) % 12, day),
            ..Default::default()
        };
        let req = tx::CategorizedTx {
            meta: m,
            account_id: acct,
            splits: vec![Split {
                category_id: cat,
                amount: Money::new(usd, 100 + (i as i64 % 5000)),
                memo: String::new(),
            }],
        };
        tx::record_expense(v.conn_mut(), &req).unwrap();
    }
    println!("seed {n} manual entries: {:?}", t0.elapsed());

    let mut ofx = String::from(
        "OFXHEADER:100\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD\n<BANKTRANLIST>\n",
    );
    for i in 0..n {
        ofx += &format!("<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>2024{:02}{:02}<TRNAMT>-{}.{:02}<FITID>B{i}<NAME>MERCHANT {}</STMTTRN>\n", 1 + (i / 28) % 12, 1 + (i % 28), 1 + (i % 90), i % 100, i % 500);
    }
    ofx += "</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n";
    let t = Instant::now();
    let st = parse_ofx(ofx.as_bytes(), Format::Ofx).unwrap().remove(0);
    println!(
        "parse {} lines ({} KiB): {:?}",
        st.transactions.len(),
        ofx.len() / 1024,
        t.elapsed()
    );
    let opts = StageOptions {
        account_id: acct,
        file_name: "b.ofx".into(),
        file_sha256: import::sha256_hex(ofx.as_bytes()),
    };
    let t = Instant::now();
    let b = import::stage(v.conn_mut(), &st, &opts).unwrap();
    let info = import::get_batch(v.conn(), b.batch_id).unwrap();
    println!(
        "stage: {:?} (new {}, possible dup {}, transfer {})",
        t.elapsed(),
        info.counts.new,
        info.counts.possible_duplicate,
        info.counts.transfer_candidate
    );
    let t = Instant::now();
    let rows = import::list_rows(v.conn(), b.batch_id, None, 0, 200).unwrap();
    println!(
        "review page (200 rows): {:?} ({} rows)",
        t.elapsed(),
        rows.len()
    );
    let t = Instant::now();
    let r = import::commit(v.conn_mut(), b.batch_id).unwrap();
    println!(
        "commit: {:?} (imported {}, matched {})",
        t.elapsed(),
        r.imported,
        r.matched
    );
    let t = Instant::now();
    let b2 = import::stage(v.conn_mut(), &st, &opts).unwrap();
    let i2 = import::get_batch(v.conn(), b2.batch_id).unwrap();
    println!(
        "re-stage same file: {:?} (duplicates {}/{})",
        t.elapsed(),
        i2.counts.duplicate,
        i2.counts.total
    );
    let t = Instant::now();
    let rb = import::rollback(v.conn_mut(), b.batch_id, "bench").unwrap();
    println!("rollback: {:?} (voided {})", t.elapsed(), rb.voided);
    assert!(journal::verify_balanced(v.conn()).unwrap().is_empty());
}
