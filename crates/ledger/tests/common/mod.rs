#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]
use database::{Passphrase, Vault, WorkspaceInit};
use finance_core::{Currency, Decimal, Money};
use ledger::accounts::*;
use ledger::*;
use std::str::FromStr;

pub struct T {
    pub _dir: tempfile::TempDir,
    pub v: Vault,
}

pub fn cur(c: &str) -> Currency {
    Currency::new(c).unwrap()
}
pub fn usd(minor: i64) -> Money {
    Money::new(cur("USD"), minor)
}
pub fn thb(minor: i64) -> Money {
    Money::new(cur("THB"), minor)
}
pub fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

pub fn setup() -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::create(
        &dir.path().join("t.lfvault"),
        &Passphrase::new("correct horse battery").unwrap(),
        &WorkspaceInit {
            name: "T".into(),
            reporting_currency: cur("USD"),
            country: "US".into(),
            date_format: "YYYY-MM-DD".into(),
            fiscal_year_start_month: 1,
            budgeting_method: "category".into(),
            is_demo: false,
        },
    )
    .unwrap();
    init_chart(v.conn_mut()).unwrap();
    T { _dir: dir, v }
}

impl T {
    pub fn conn(&mut self) -> &mut rusqlite::Connection {
        self.v.conn_mut()
    }
    pub fn account(
        &mut self,
        name: &str,
        kind: AccountKind,
        subtype: &str,
        c: &str,
        opening: Option<i64>,
    ) -> AccountId {
        create_account(
            self.conn(),
            &NewAccount {
                name: name.into(),
                kind,
                subtype: subtype.into(),
                currency: cur(c),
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
                opening_balance: opening.map(|m| Money::new(cur(c), m)),
                opening_date: opening.map(|_| "2026-01-01".to_string()),
            },
        )
        .unwrap()
    }
    pub fn checking(&mut self, name: &str, opening: i64) -> AccountId {
        self.account(name, AccountKind::Asset, "checking", "USD", Some(opening))
    }
    pub fn category(&mut self, name: &str) -> AccountId {
        self.conn()
            .query_row(
                "SELECT id FROM accounts WHERE name = ?1 AND kind IN ('income','expense')",
                [name],
                |r| r.get(0),
            )
            .unwrap()
    }
    pub fn balance(&mut self, id: AccountId) -> balances::AccountBalance {
        balances::account_balances(self.conn(), None)
            .unwrap()
            .into_iter()
            .find(|b| b.account_id == id)
            .unwrap()
    }
}

pub fn meta(date: &str) -> Meta {
    Meta {
        date: date.into(),
        ..Default::default()
    }
}

pub fn single(
    meta: Meta,
    account: AccountId,
    category: AccountId,
    amount: Money,
) -> tx::CategorizedTx {
    tx::CategorizedTx {
        meta,
        account_id: account,
        splits: vec![Split {
            category_id: category,
            amount,
            memo: String::new(),
        }],
    }
}
