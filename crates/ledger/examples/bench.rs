//! Benchmark: bulk-load N synthetic expenses, then time the hot queries.
//! Usage: cargo run --release -p ledger --example bench -- 100000
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use database::{Passphrase, Vault, WorkspaceInit};
use finance_core::Currency;
use ledger::{accounts::*, balances, register::*, *};
use std::time::Instant;

fn main() {
    let n: i64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(100_000);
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
    let cats = list_accounts(v.conn(), &[AccountKind::Expense], false).unwrap();
    let t0 = Instant::now();
    {
        let tx = v.conn_mut().transaction().unwrap();
        let mut e = tx.prepare("INSERT INTO journal_entries (uuid, entry_date, kind, memo, created_at, updated_at) VALUES (?1,?2,'expense',?3,'t','t')").unwrap();
        let mut p = tx.prepare("INSERT INTO postings (entry_id, account_id, amount_minor, currency, position) VALUES (?1,?2,?3,'USD',?4)").unwrap();
        for i in 0..n {
            let day = 1 + (i % 28);
            let month = 1 + ((i / 28) % 12);
            let year = 2020 + ((i / 336) % 6);
            let amt = 100 + (i * 7919) % 20_000;
            e.execute((
                format!("u{i}"),
                format!("{year}-{month:02}-{day:02}"),
                format!("Purchase {i}"),
            ))
            .unwrap();
            let id = tx.last_insert_rowid();
            p.execute((id, acct, -amt, 0)).unwrap();
            p.execute((id, cats[(i as usize) % cats.len()].id, amt, 1))
                .unwrap();
        }
        drop((e, p));
        tx.commit().unwrap();
    }
    println!("loaded {n} entries in {:?}", t0.elapsed());
    let q = |after, search: Option<&str>| RegisterQuery {
        account_id: acct,
        search: search.map(Into::into),
        from: None,
        to: None,
        status: None,
        category_id: None,
        newest_first: true,
        limit: Some(100),
        after,
    };
    let t = Instant::now();
    let page = register(v.conn(), &q(None, None)).unwrap();
    println!(
        "register first page (100 rows, newest first): {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let _ = register(v.conn(), &q(page.next.clone(), None)).unwrap();
    println!(
        "register 2nd page (keyset):                     {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let s = register(v.conn(), &q(None, Some("Purchase 99"))).unwrap();
    println!(
        "register search 'Purchase 99' ({} rows):        {:?}",
        s.rows.len(),
        t.elapsed()
    );
    let t = Instant::now();
    let f = balances::period_flow(v.conn(), usd, "2020-01-01", "2026-12-31").unwrap();
    println!(
        "period_flow all-time ({} categories):          {:?}",
        f.by_category.len(),
        t.elapsed()
    );
    let t = Instant::now();
    let _ = balances::period_flow(v.conn(), usd, "2026-06-01", "2026-06-30").unwrap();
    println!(
        "period_flow one month (dashboard):              {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let _ = balances::net_worth(v.conn(), usd, "2026-12-31").unwrap();
    println!(
        "net_worth:                                      {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let _ = balances::monthly_series(v.conn(), usd, "2026-12-31", 12).unwrap();
    println!(
        "monthly_series (12 months):                     {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let _ = recent_entries_probe(&v);
    println!(
        "recent_entries(10):                             {:?}",
        t.elapsed()
    );
}
fn recent_entries_probe(v: &Vault) -> usize {
    ledger::register::recent_entries(v.conn(), 10)
        .unwrap()
        .len()
}
