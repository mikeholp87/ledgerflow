//! Transaction rules: "if the payee contains X, categorise as Y".
//!
//! Rules are conditions (all must match) plus actions. They are evaluated
//! while a statement is being staged for import and only ever set fields on
//! the staged row; they never touch posted transactions. The first matching
//! rule (lowest priority number, then oldest) wins each field.
//! Regular expressions use the `regex` crate (linear time, size-limited), so a
//! hostile pattern cannot stall the app.

use crate::accounts::get_account;
use crate::error::{invalid, LedgerError, Result};
use crate::types::*;
use database::now_rfc3339;
use finance_core::{Decimal, Money};
use regex::{Regex, RegexBuilder};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Payee,
    Memo,
    /// Absolute amount (so "over 100" works for spending and income alike).
    Amount,
    /// `in` (money into the account) or `out`.
    Direction,
    /// Statement account id.
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Contains,
    Equals,
    StartsWith,
    EndsWith,
    Regex,
    Gt,
    Gte,
    Lt,
    Lte,
    Is,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Condition {
    pub field: Field,
    pub op: Op,
    pub value: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Actions {
    pub set_category: Option<AccountId>,
    pub set_payee: Option<String>,
    #[serde(default)]
    pub add_tags: Vec<String>,
    pub set_classification: Option<Classification>,
    /// Import matching rows as a transfer to this account (e.g. card payments).
    pub transfer_account: Option<AccountId>,
}

impl Actions {
    fn is_empty(&self) -> bool {
        self.set_category.is_none()
            && self
                .set_payee
                .as_deref()
                .is_none_or(|p| p.trim().is_empty())
            && self.add_tags.is_empty()
            && self.set_classification.is_none()
            && self.transfer_account.is_none()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    pub name: String,
    #[serde(default = "default_priority")]
    pub priority: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub conditions: Vec<Condition>,
    pub actions: Actions,
}
fn default_priority() -> i64 {
    100
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    pub id: i64,
    pub name: String,
    pub priority: i64,
    pub enabled: bool,
    pub conditions: Vec<Condition>,
    pub actions: Actions,
}

fn build_regex(pattern: &str) -> Result<Regex> {
    if pattern.chars().count() > 200 {
        return invalid("pattern is too long (max 200 characters)");
    }
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(256 * 1024)
        .dfa_size_limit(1024 * 1024)
        .build()
        .map_err(|e| LedgerError::Validation(format!("invalid pattern: {e}")))
}

fn validate(conn: &Connection, r: &RuleInput) -> Result<()> {
    let name = r.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return invalid("rule name must be 1-120 characters");
    }
    if r.conditions.is_empty() {
        return invalid("add at least one condition (a rule with none would match everything)");
    }
    if r.conditions.len() > 10 {
        return invalid("at most 10 conditions per rule");
    }
    if r.actions.is_empty() {
        return invalid("choose at least one action");
    }
    for c in &r.conditions {
        let v = c.value.trim();
        if v.is_empty() {
            return invalid("every condition needs a value");
        }
        match (c.field, c.op) {
            (
                Field::Payee | Field::Memo,
                Op::Contains | Op::Equals | Op::StartsWith | Op::EndsWith,
            ) => {}
            (Field::Payee | Field::Memo, Op::Regex) => {
                build_regex(v)?;
            }
            (Field::Amount, Op::Equals | Op::Gt | Op::Gte | Op::Lt | Op::Lte) => {
                if Decimal::from_str(v).is_err_and(|_| true)
                    || Decimal::from_str(v).is_ok_and(|d| d < Decimal::ZERO)
                {
                    return invalid("amount must be a positive number like 25.00");
                }
            }
            (Field::Direction, Op::Is) => {
                if v != "in" && v != "out" {
                    return invalid("direction must be \"in\" or \"out\"");
                }
            }
            (Field::Account, Op::Is) => {
                let id: i64 = v.parse().map_err(|_| {
                    LedgerError::Validation("account condition needs an account".into())
                })?;
                if !get_account(conn, id)?.kind.is_real() {
                    return invalid("choose an asset or liability account");
                }
            }
            _ => return invalid("that comparison does not apply to this field"),
        }
    }
    let a = &r.actions;
    if let Some(cat) = a.set_category {
        let k = get_account(conn, cat)?.kind;
        if !matches!(k, AccountKind::Income | AccountKind::Expense) {
            return invalid("the category must be an income or expense category");
        }
    }
    if let Some(t) = a.transfer_account {
        if !get_account(conn, t)?.kind.is_real() {
            return invalid("a transfer target must be an asset or liability account");
        }
        if a.set_category.is_some() {
            return invalid("a rule cannot both categorise and mark a transfer");
        }
    }
    if a.add_tags
        .iter()
        .any(|t| t.trim().is_empty() || t.chars().count() > 60)
    {
        return invalid("tags must be 1-60 characters");
    }
    if a.set_payee
        .as_deref()
        .is_some_and(|p| p.chars().count() > 200)
    {
        return invalid("payee must be at most 200 characters");
    }
    Ok(())
}

pub fn create_rule(conn: &Connection, r: &RuleInput) -> Result<i64> {
    validate(conn, r)?;
    let now = now_rfc3339();
    conn.execute(
        "INSERT INTO transaction_rules (name, priority, enabled, conditions_json, actions_json, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?6)",
        params![
            r.name.trim(),
            r.priority,
            i64::from(r.enabled),
            serde_json::to_string(&r.conditions).map_err(|e| LedgerError::Validation(e.to_string()))?,
            serde_json::to_string(&r.actions).map_err(|e| LedgerError::Validation(e.to_string()))?,
            now
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update_rule(conn: &Connection, id: i64, r: &RuleInput) -> Result<()> {
    validate(conn, r)?;
    let n = conn.execute(
        "UPDATE transaction_rules SET name=?2, priority=?3, enabled=?4, conditions_json=?5, actions_json=?6, updated_at=?7 WHERE id=?1",
        params![
            id,
            r.name.trim(),
            r.priority,
            i64::from(r.enabled),
            serde_json::to_string(&r.conditions).map_err(|e| LedgerError::Validation(e.to_string()))?,
            serde_json::to_string(&r.actions).map_err(|e| LedgerError::Validation(e.to_string()))?,
            now_rfc3339()
        ],
    )?;
    if n == 0 {
        return Err(LedgerError::NotFound(format!("rule #{id}")));
    }
    Ok(())
}

/// Rules are configuration, not ledger data, so they can be removed outright.
/// Transactions they already categorised keep their categories.
pub fn delete_rule(conn: &Connection, id: i64) -> Result<()> {
    if conn.execute("DELETE FROM transaction_rules WHERE id = ?1", [id])? == 0 {
        return Err(LedgerError::NotFound(format!("rule #{id}")));
    }
    Ok(())
}

pub fn list_rules(conn: &Connection) -> Result<Vec<Rule>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, priority, enabled, conditions_json, actions_json FROM transaction_rules ORDER BY priority, id",
    )?;
    let raw: Vec<(i64, String, i64, bool, String, String)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    raw.into_iter()
        .map(|(id, name, priority, enabled, c, a)| {
            Ok(Rule {
                id,
                name,
                priority,
                enabled,
                conditions: serde_json::from_str(&c)
                    .map_err(|e| LedgerError::Validation(format!("rule #{id} is corrupt: {e}")))?,
                actions: serde_json::from_str(&a)
                    .map_err(|e| LedgerError::Validation(format!("rule #{id} is corrupt: {e}")))?,
            })
        })
        .collect()
}

pub fn get_rule(conn: &Connection, id: i64) -> Result<Rule> {
    list_rules(conn)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| LedgerError::NotFound(format!("rule #{id}")))
}

/// What a rule set decided for one row. `rule_id` is the first rule that set anything.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Applied {
    pub category: Option<AccountId>,
    pub payee: Option<String>,
    pub tags: Vec<String>,
    pub classification: Option<Classification>,
    pub transfer_account: Option<AccountId>,
    pub rule_ids: Vec<i64>,
}

/// The row being tested.
pub struct RowCtx<'a> {
    pub payee: &'a str,
    pub memo: &'a str,
    pub amount: Money,
    pub account_id: AccountId,
}

struct Compiled {
    rule: Rule,
    regexes: Vec<Option<Regex>>,
}

pub struct RuleSet(Vec<Compiled>);

impl RuleSet {
    /// Enabled rules in evaluation order.
    pub fn load(conn: &Connection) -> Result<Self> {
        let mut v = vec![];
        for rule in list_rules(conn)?.into_iter().filter(|r| r.enabled) {
            let regexes = rule
                .conditions
                .iter()
                .map(|c| {
                    if c.op == Op::Regex {
                        build_regex(c.value.trim()).ok()
                    } else {
                        None
                    }
                })
                .collect();
            v.push(Compiled { rule, regexes });
        }
        Ok(Self(v))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn apply(&self, ctx: &RowCtx) -> Applied {
        let mut out = Applied::default();
        for c in &self.0 {
            if !c.matches(ctx) {
                continue;
            }
            let a = &c.rule.actions;
            let mut used = false;
            if out.category.is_none() && out.transfer_account.is_none() {
                if let Some(cat) = a.set_category {
                    out.category = Some(cat);
                    used = true;
                } else if let Some(t) = a.transfer_account {
                    out.transfer_account = Some(t);
                    used = true;
                }
            }
            if out.payee.is_none() {
                if let Some(p) = a.set_payee.as_ref().filter(|p| !p.trim().is_empty()) {
                    out.payee = Some(p.trim().to_string());
                    used = true;
                }
            }
            if out.classification.is_none() {
                if let Some(k) = a.set_classification {
                    out.classification = Some(k);
                    used = true;
                }
            }
            for t in &a.add_tags {
                if !out.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    out.tags.push(t.trim().to_string());
                    used = true;
                }
            }
            if used {
                out.rule_ids.push(c.rule.id);
            }
        }
        out
    }
}

impl Compiled {
    fn matches(&self, ctx: &RowCtx) -> bool {
        self.rule
            .conditions
            .iter()
            .zip(&self.regexes)
            .all(|(c, rx)| cond_matches(c, rx.as_ref(), ctx))
    }
}

fn cond_matches(c: &Condition, rx: Option<&Regex>, ctx: &RowCtx) -> bool {
    let v = c.value.trim();
    match c.field {
        Field::Payee | Field::Memo => {
            let hay = if c.field == Field::Payee {
                ctx.payee
            } else {
                ctx.memo
            };
            let (h, n) = (hay.to_lowercase(), v.to_lowercase());
            match c.op {
                Op::Contains => h.contains(&n),
                Op::Equals => h.trim() == n,
                Op::StartsWith => h.starts_with(&n),
                Op::EndsWith => h.ends_with(&n),
                Op::Regex => rx.is_some_and(|r| r.is_match(hay)),
                _ => false,
            }
        }
        Field::Amount => {
            let Ok(want) = Decimal::from_str(v) else {
                return false;
            };
            let have = ctx.amount.to_decimal().abs();
            match c.op {
                Op::Equals => have == want,
                Op::Gt => have > want,
                Op::Gte => have >= want,
                Op::Lt => have < want,
                Op::Lte => have <= want,
                _ => false,
            }
        }
        Field::Direction => (v == "in") == (ctx.amount.minor() > 0) && (v == "in" || v == "out"),
        Field::Account => v.parse::<i64>().is_ok_and(|id| id == ctx.account_id),
    }
}

/// Dry-run for the UI: which rules match a sample row and what they would do.
pub fn test_rules(
    conn: &Connection,
    payee: &str,
    memo: &str,
    amount: Money,
    account_id: AccountId,
) -> Result<Applied> {
    let set = RuleSet::load(conn)?;
    Ok(set.apply(&RowCtx {
        payee,
        memo,
        amount,
        account_id,
    }))
}
