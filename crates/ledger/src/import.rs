//! Statement import: stage -> review -> commit -> (optionally) roll back.
//!
//! Staging parses nothing into the ledger. Each statement line becomes an
//! `import_rows` record with a status:
//!
//! * `new`                 no match anywhere
//! * `duplicate`           same institution id (or identical re-import) already in the ledger
//! * `possible_duplicate`  an existing entry on this account with the same amount a few days apart
//! * `transfer_candidate`  an uncategorised entry of opposite amount in another account
//! * `conflict`            same institution id as an earlier line but a different amount/date
//! * `wrong_currency`      line is not in the target account's currency
//!
//! De-duplication rules (the point of this module):
//! 1. A line with an institution transaction id is a duplicate **only** if that
//!    exact id was already imported for the account. Two purchases with the
//!    same date/amount/payee but different ids are both kept (scenario F), and
//!    re-importing a file with stable ids adds nothing (scenario E). A partial
//!    unique index in the database backs this up.
//! 2. Lines without an id are compared by fingerprint *with multiplicity*: a
//!    file holding two identical coffees imports both once, and re-importing it
//!    skips both, not just one.
//! 3. Fuzzy matches (amount + date window) are never discarded silently: they
//!    are shown for review; the default is to link the line to the existing
//!    entry (which marks it cleared), not to drop it.

use crate::accounts::{get_account, system_account};
use crate::error::{invalid, LedgerError, Result};
use crate::journal::{
    entry_from_snapshot, normalize_payee, post_entry_tx, replace_entry_tx, snapshot_of,
    void_entry_tx,
};
use crate::rules::{RowCtx, RuleSet};
use crate::tx::{build_categorized, build_transfer, CategorizedTx, TransferTx};
use crate::types::*;
use database::{new_uuid, now_rfc3339};
use finance_core::{Currency, Money};
use importers::{Format, ParsedStatement};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// Days either side of a statement date in which an existing entry may match.
pub const MATCH_WINDOW_DAYS: i64 = 3;

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn fingerprint(
    account: AccountId,
    date: &str,
    minor: i64,
    cur: &str,
    payee: &str,
    memo: &str,
) -> String {
    sha256_hex(
        format!(
            "v1|{account}|{date}|{minor}|{cur}|{}|{}",
            norm(payee),
            norm(memo)
        )
        .as_bytes(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Import,
    Skip,
    Match,
    Transfer,
}
impl Decision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Skip => "skip",
            Self::Match => "match",
            Self::Transfer => "transfer",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "import" => Self::Import,
            "skip" => Self::Skip,
            "match" => Self::Match,
            "transfer" => Self::Transfer,
            _ => return invalid(format!("unknown decision {s:?}")),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSplit {
    category_id: i64,
    amount_minor: i64,
    memo: String,
}

// ---------------------------------------------------------------- chart lookups

struct Chart {
    cats: Vec<(i64, AccountKind, String, Option<String>)>,
    reals: Vec<(i64, String, Option<Currency>)>,
}

impl Chart {
    #[allow(clippy::type_complexity)]
    fn load(conn: &Connection) -> Result<Self> {
        let mut stmt = conn.prepare(
            "SELECT a.id, a.kind, lower(a.name), lower(p.name), a.currency
             FROM accounts a LEFT JOIN accounts p ON p.id = a.parent_id WHERE a.is_archived = 0",
        )?;
        let rows: Vec<(i64, String, String, Option<String>, Option<String>)> = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let (mut cats, mut reals) = (vec![], vec![]);
        for (id, kind, name, parent, cur) in rows {
            let kind = AccountKind::parse(&kind)?;
            if kind.is_real() {
                reals.push((id, name, cur.and_then(|c| Currency::new(&c).ok())));
            } else if matches!(kind, AccountKind::Income | AccountKind::Expense) {
                cats.push((id, kind, name, parent));
            }
        }
        Ok(Self { cats, reals })
    }

    fn kind_of(&self, id: i64) -> Option<AccountKind> {
        self.cats.iter().find(|c| c.0 == id).map(|c| c.1)
    }

    /// `Parent:Child` or `Child`; matches by the last segment, preferring a parent match.
    fn category(&self, hint: &str, want: AccountKind) -> Option<i64> {
        let parts: Vec<String> = hint
            .split(':')
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let last = parts.last()?;
        let parent = parts.len().checked_sub(2).and_then(|i| parts.get(i));
        let mut hits = self.cats.iter().filter(|c| c.1 == want && &c.2 == last);
        let all: Vec<_> = hits.by_ref().collect();
        all.iter()
            .find(|c| parent.is_some() && c.3.as_ref() == parent)
            .or_else(|| all.first())
            .map(|c| c.0)
    }

    fn account(&self, name: &str, cur: Currency, not: AccountId) -> Option<i64> {
        let n = name.trim().to_lowercase();
        self.reals
            .iter()
            .find(|a| a.1 == n && a.0 != not && a.2 == Some(cur))
            .map(|a| a.0)
    }
}

// ---------------------------------------------------------------- staging

#[derive(Debug, Clone)]
pub struct StageOptions {
    pub account_id: AccountId,
    pub file_name: String,
    pub file_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StageResult {
    pub batch_id: i64,
    /// Set when the exact same file was already committed for this account.
    pub same_file_committed_at: Option<String>,
}

fn candidate_same_account(
    tx: &Connection,
    account: AccountId,
    date: &str,
    minor: i64,
    used: &HashSet<i64>,
) -> Result<Option<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT e.id FROM postings p JOIN journal_entries e ON e.id = p.entry_id
         WHERE p.account_id = ?1 AND p.amount_minor = ?2
           AND p.entry_date BETWEEN date(?3, ?4) AND date(?3, ?5)
           AND e.voided_by_entry_id IS NULL AND e.kind <> 'reversal'
           AND NOT EXISTS (SELECT 1 FROM import_links l WHERE l.entry_id = e.id AND l.account_id = ?1 AND l.active = 1)
         ORDER BY abs(julianday(p.entry_date) - julianday(?3)), e.id",
    )?;
    let ids: Vec<i64> = stmt
        .query_map(
            params![
                account,
                minor,
                date,
                format!("-{MATCH_WINDOW_DAYS} days"),
                format!("+{MATCH_WINDOW_DAYS} days")
            ],
            |r| r.get(0),
        )?
        .collect::<std::result::Result<_, _>>()?;
    Ok(ids.into_iter().find(|id| !used.contains(id)))
}

/// An entry in another real account that is `Uncategorized` on its other side
/// with the opposite amount: the other half of a transfer, imported as spending/income.
fn candidate_transfer(
    tx: &Connection,
    account: AccountId,
    cur: &str,
    date: &str,
    minor: i64,
    used: &HashSet<i64>,
) -> Result<Option<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT e.id FROM postings p
           JOIN accounts a ON a.id = p.account_id
           JOIN journal_entries e ON e.id = p.entry_id
         WHERE p.account_id <> ?1 AND a.kind IN ('asset','liability') AND p.currency = ?2
           AND p.amount_minor = ?3 AND p.status <> 'reconciled'
           AND p.entry_date BETWEEN date(?4, ?5) AND date(?4, ?6)
           AND e.voided_by_entry_id IS NULL AND e.kind IN ('income','expense')
           AND (SELECT count(*) FROM postings q WHERE q.entry_id = e.id) = 2
           AND EXISTS (SELECT 1 FROM postings q JOIN accounts c ON c.id = q.account_id
                       WHERE q.entry_id = e.id AND c.is_system = 1
                         AND c.subtype IN ('uncategorized','uncategorized_income'))
         ORDER BY abs(julianday(p.entry_date) - julianday(?4)), e.id",
    )?;
    let ids: Vec<i64> = stmt
        .query_map(
            params![
                account,
                cur,
                -minor,
                date,
                format!("-{MATCH_WINDOW_DAYS} days"),
                format!("+{MATCH_WINDOW_DAYS} days")
            ],
            |r| r.get(0),
        )?
        .collect::<std::result::Result<_, _>>()?;
    Ok(ids.into_iter().find(|id| !used.contains(id)))
}

struct Classified {
    status: &'static str,
    detail: String,
    match_entry: Option<i64>,
    decision: Decision,
}

/// Parse results -> staged batch. Nothing here changes a balance.
pub fn stage(conn: &mut Connection, st: &ParsedStatement, o: &StageOptions) -> Result<StageResult> {
    let account = get_account(conn, o.account_id)?;
    if !account.kind.is_real() {
        return invalid("choose an asset or liability account to import into");
    }
    let acct_cur = account
        .currency
        .ok_or_else(|| LedgerError::Validation("account has no currency".into()))?;
    if st.transactions.is_empty() {
        return invalid(if st.errors.is_empty() {
            "the file has no transactions".to_string()
        } else {
            format!(
                "no usable rows; first problem: {}",
                st.errors.first().map_or("", |e| e.message.as_str())
            )
        });
    }
    if let Some(c) = st.currency {
        if c != acct_cur {
            return invalid(format!(
                "this statement is in {c} but \"{}\" holds {acct_cur}; pick an account in {c}",
                account.name
            ));
        }
    }
    let tx = conn.transaction()?;
    let same_file: Option<String> = tx
        .query_row(
            "SELECT committed_at FROM import_batches WHERE file_sha256 = ?1 AND account_id = ?2 AND status = 'committed' ORDER BY id DESC LIMIT 1",
            params![o.file_sha256, o.account_id],
            |r| r.get(0),
        )
        .optional()?;
    tx.execute(
        "INSERT INTO import_batches (uuid, source_format, file_name, file_sha256, account_id, currency, status,
             statement_balance_minor, statement_balance_date, parse_errors_json, warnings_json, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,'staged',?7,?8,?9,?10,?11)",
        params![
            new_uuid(),
            st.format.as_str(),
            o.file_name.chars().take(200).collect::<String>(),
            o.file_sha256,
            o.account_id,
            acct_cur.code(),
            st.ledger_balance.map(|m| m.minor()),
            st.balance_date,
            serde_json::to_string(&st.errors).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&st.warnings).unwrap_or_else(|_| "[]".into()),
            now_rfc3339()
        ],
    )?;
    let batch_id = tx.last_insert_rowid();
    let chart = Chart::load(&tx)?;
    let rules = RuleSet::load(&tx)?;
    let unc_exp = system_account(&tx, "uncategorized")?;
    let unc_inc = system_account(&tx, "uncategorized_income")?;

    let mut seen_ext: HashMap<String, (i64, String)> = HashMap::new();
    let mut fp_seen: HashMap<String, usize> = HashMap::new();
    let mut used: HashSet<i64> = HashSet::new();

    for t in &st.transactions {
        let minor = t.amount.minor();
        let cur = t.amount.currency();
        let fp = fingerprint(o.account_id, &t.date, minor, cur.code(), &t.payee, &t.memo);
        let skip = |status: &'static str, detail: String, m: Option<i64>| Classified {
            status,
            detail,
            match_entry: m,
            decision: Decision::Skip,
        };
        let mut c: Option<Classified> = None;

        if cur != acct_cur {
            c = Some(skip(
                "wrong_currency",
                format!("{cur} line in a {acct_cur} account; import it into an account in {cur}"),
                None,
            ));
        }
        if c.is_none() {
            if let Some(id) = &t.external_id {
                if let Some((m0, d0)) = seen_ext.get(id) {
                    c = Some(if *m0 == minor && *d0 == t.date {
                        skip(
                            "duplicate",
                            "same transaction id appears earlier in this file".into(),
                            None,
                        )
                    } else {
                        skip(
                            "conflict",
                            "same transaction id as an earlier line but a different amount or date"
                                .into(),
                            None,
                        )
                    });
                } else {
                    let link: Option<(i64, String, i64)> = tx
                        .query_row(
                            "SELECT amount_minor, date, entry_id FROM import_links WHERE account_id = ?1 AND external_id = ?2 AND active = 1",
                            params![o.account_id, id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    if let Some((m0, d0, entry)) = link {
                        c = Some(if m0 == minor && d0 == t.date {
                            skip(
                                "duplicate",
                                "this transaction id was already imported".into(),
                                Some(entry),
                            )
                        } else {
                            skip("conflict", "this transaction id was imported before with a different amount or date".into(), Some(entry))
                        });
                    }
                }
                seen_ext
                    .entry(id.clone())
                    .or_insert((minor, t.date.clone()));
            } else {
                let n = fp_seen.entry(fp.clone()).or_insert(0);
                let before: i64 = tx.query_row(
                    "SELECT count(*) FROM import_links WHERE account_id = ?1 AND fingerprint = ?2 AND active = 1 AND external_id IS NULL",
                    params![o.account_id, fp],
                    |r| r.get(0),
                )?;
                if i64::try_from(*n).unwrap_or(i64::MAX) < before {
                    c = Some(skip(
                        "duplicate",
                        "an identical line was already imported".into(),
                        None,
                    ));
                }
                *n += 1;
            }
        }
        if c.is_none() {
            if let Some(e) = candidate_same_account(&tx, o.account_id, &t.date, minor, &used)? {
                used.insert(e);
                c = Some(Classified {
                    status: "possible_duplicate",
                    detail: "an entry with the same amount already exists within a few days".into(),
                    match_entry: Some(e),
                    decision: Decision::Match,
                });
            }
        }
        if c.is_none() {
            if let Some(e) =
                candidate_transfer(&tx, o.account_id, cur.code(), &t.date, minor, &used)?
            {
                used.insert(e);
                c = Some(Classified {
                    status: "transfer_candidate",
                    detail:
                        "looks like the other side of a transfer already imported as uncategorised"
                            .into(),
                    match_entry: Some(e),
                    decision: Decision::Import,
                });
            }
        }
        let c = c.unwrap_or(Classified {
            status: "new",
            detail: String::new(),
            match_entry: None,
            decision: Decision::Import,
        });

        // Fill categorisation for rows that may be imported as new entries.
        let (mut final_payee, mut category, mut transfer, mut tags, mut class) = (
            t.payee.clone(),
            None::<i64>,
            None::<i64>,
            Vec::<String>::new(),
            Classification::Personal,
        );
        let mut splits: Vec<StoredSplit> = vec![];
        let mut rule_id: Option<i64> = None;
        let mut detail = c.detail.clone();
        if matches!(c.decision, Decision::Import) {
            let want = if minor < 0 {
                AccountKind::Expense
            } else {
                AccountKind::Income
            };
            if let Some(h) = &t.category_hint {
                category = chart.category(h, want);
            }
            transfer = t
                .transfer_hint
                .as_deref()
                .and_then(|n| chart.account(n, cur, o.account_id));
            if category.is_none() && transfer.is_none() && !t.payee.is_empty() {
                let d: Option<i64> = tx
                    .query_row(
                        "SELECT default_category_id FROM payees WHERE normalized_name = ?1",
                        [normalize_payee(&t.payee)],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                category = d.filter(|id| chart.kind_of(*id) == Some(want));
            }
            if !t.splits.is_empty() && transfer.is_none() {
                for s in &t.splits {
                    let cat = chart
                        .category(&s.category_hint, want)
                        .unwrap_or(if minor < 0 { unc_exp } else { unc_inc });
                    splits.push(StoredSplit {
                        category_id: cat,
                        amount_minor: s.amount.minor().saturating_abs(),
                        memo: s.memo.clone(),
                    });
                }
            }
            let applied = rules.apply(&RowCtx {
                payee: &t.payee,
                memo: &t.memo,
                amount: t.amount,
                account_id: o.account_id,
            });
            if let Some(cat) = applied.category {
                if chart.kind_of(cat) == Some(want) {
                    category = Some(cat);
                    transfer = None;
                    splits.clear();
                } else {
                    detail =
                        format!("rule category ignored: wrong direction for this line. {detail}")
                            .trim()
                            .to_string();
                }
            }
            if let Some(tr) = applied.transfer_account {
                if chart.reals.iter().any(|a| a.0 == tr && a.2 == Some(cur)) && tr != o.account_id {
                    transfer = Some(tr);
                    category = None;
                    splits.clear();
                }
            }
            if let Some(p) = applied.payee {
                final_payee = p;
            }
            tags = applied.tags;
            if let Some(k) = applied.classification {
                class = k;
            }
            rule_id = applied.rule_ids.first().copied();
        }
        tx.execute(
            "INSERT INTO import_rows (batch_id, row_no, date, amount_minor, currency, payee, memo, external_id, check_number,
                fingerprint, status, status_detail, match_entry_id, decision, final_payee, category_id, transfer_account_id,
                tags_json, classification, splits_json, rule_id)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
            params![
                batch_id,
                i64::try_from(t.row_no).unwrap_or(0),
                t.date,
                minor,
                cur.code(),
                t.payee,
                t.memo,
                t.external_id,
                t.check_number,
                fp,
                c.status,
                detail,
                c.match_entry,
                c.decision.as_str(),
                final_payee,
                category,
                transfer,
                serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into()),
                class.as_str(),
                serde_json::to_string(&splits).unwrap_or_else(|_| "[]".into()),
                rule_id
            ],
        )?;
    }
    tx.commit()?;
    Ok(StageResult {
        batch_id,
        same_file_committed_at: same_file,
    })
}

// ---------------------------------------------------------------- reading

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub total: i64,
    pub new: i64,
    pub duplicate: i64,
    pub possible_duplicate: i64,
    pub transfer_candidate: i64,
    pub conflict: i64,
    pub wrong_currency: i64,
    pub will_import: i64,
    pub will_skip: i64,
    pub will_match: i64,
    pub will_transfer: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchInfo {
    pub id: i64,
    pub uuid: String,
    pub source_format: String,
    pub file_name: String,
    pub account_id: AccountId,
    pub account_name: String,
    pub currency: String,
    pub status: String,
    pub created_at: String,
    pub committed_at: Option<String>,
    pub rolled_back_at: Option<String>,
    pub rollback_reason: String,
    pub statement_balance: Option<Money>,
    pub statement_balance_date: Option<String>,
    pub parse_errors: serde_json::Value,
    pub warnings: serde_json::Value,
    pub counts: Counts,
}

pub fn get_batch(conn: &Connection, id: i64) -> Result<BatchInfo> {
    let mut b = conn
        .query_row(
            "SELECT b.id, b.uuid, b.source_format, b.file_name, b.account_id, a.name, b.currency, b.status, b.created_at,
                    b.committed_at, b.rolled_back_at, b.rollback_reason, b.statement_balance_minor, b.statement_balance_date,
                    b.parse_errors_json, b.warnings_json
             FROM import_batches b JOIN accounts a ON a.id = b.account_id WHERE b.id = ?1",
            [id],
            |r| {
                let cur: String = r.get(6)?;
                let bal: Option<i64> = r.get(12)?;
                let errs: String = r.get(14)?;
                let warns: String = r.get(15)?;
                Ok(BatchInfo {
                    id: r.get(0)?,
                    uuid: r.get(1)?,
                    source_format: r.get(2)?,
                    file_name: r.get(3)?,
                    account_id: r.get(4)?,
                    account_name: r.get(5)?,
                    statement_balance: bal.and_then(|m| Currency::new(&cur).ok().map(|c| Money::new(c, m))),
                    currency: cur,
                    status: r.get(7)?,
                    created_at: r.get(8)?,
                    committed_at: r.get(9)?,
                    rolled_back_at: r.get(10)?,
                    rollback_reason: r.get(11)?,
                    statement_balance_date: r.get(13)?,
                    parse_errors: serde_json::from_str(&errs).unwrap_or_default(),
                    warnings: serde_json::from_str(&warns).unwrap_or_default(),
                    counts: Counts::default(),
                })
            },
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("import #{id}")))?;
    let mut stmt = conn.prepare("SELECT status, decision, count(*) FROM import_rows WHERE batch_id = ?1 GROUP BY status, decision")?;
    let rows: Vec<(String, String, i64)> = stmt
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let c = &mut b.counts;
    for (status, decision, n) in rows {
        c.total += n;
        match status.as_str() {
            "new" => c.new += n,
            "duplicate" => c.duplicate += n,
            "possible_duplicate" => c.possible_duplicate += n,
            "transfer_candidate" => c.transfer_candidate += n,
            "conflict" => c.conflict += n,
            "wrong_currency" => c.wrong_currency += n,
            _ => {}
        }
        match decision.as_str() {
            "import" => c.will_import += n,
            "skip" => c.will_skip += n,
            "match" => c.will_match += n,
            "transfer" => c.will_transfer += n,
            _ => {}
        }
    }
    Ok(b)
}

pub fn list_batches(conn: &Connection) -> Result<Vec<BatchInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM import_batches WHERE status <> 'discarded' ORDER BY id DESC LIMIT 200",
    )?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    ids.into_iter().map(|id| get_batch(conn, id)).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct MatchInfo {
    pub entry_id: i64,
    pub date: String,
    pub payee: Option<String>,
    pub memo: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportRow {
    pub id: i64,
    pub row_no: i64,
    pub date: String,
    pub amount: Money,
    pub payee: String,
    pub memo: String,
    pub external_id: Option<String>,
    pub check_number: String,
    pub status: String,
    pub status_detail: String,
    pub decision: Decision,
    pub final_payee: String,
    pub category_id: Option<AccountId>,
    pub category_name: Option<String>,
    pub transfer_account_id: Option<AccountId>,
    pub transfer_account_name: Option<String>,
    pub tags: Vec<String>,
    pub classification: String,
    pub split_count: usize,
    pub rule_id: Option<i64>,
    pub rule_name: Option<String>,
    pub matched: Option<MatchInfo>,
    pub entry_id: Option<i64>,
}

pub fn list_rows(
    conn: &Connection,
    batch_id: i64,
    status: Option<&str>,
    offset: i64,
    limit: i64,
) -> Result<Vec<ImportRow>> {
    let limit = limit.clamp(1, 500);
    let mut stmt = conn.prepare(
        "SELECT r.id, r.row_no, r.date, r.amount_minor, r.currency, r.payee, r.memo, r.external_id, r.check_number,
                r.status, r.status_detail, r.decision, r.final_payee, r.category_id, c.name, r.transfer_account_id, t.name,
                r.tags_json, r.classification, r.splits_json, r.rule_id, tr.name,
                r.match_entry_id, me.entry_date, mp.name, me.memo, me.kind, r.entry_id
         FROM import_rows r
           LEFT JOIN accounts c ON c.id = r.category_id
           LEFT JOIN accounts t ON t.id = r.transfer_account_id
           LEFT JOIN transaction_rules tr ON tr.id = r.rule_id
           LEFT JOIN journal_entries me ON me.id = r.match_entry_id
           LEFT JOIN payees mp ON mp.id = me.payee_id
         WHERE r.batch_id = ?1 AND (?2 IS NULL OR r.status = ?2)
         ORDER BY r.row_no LIMIT ?3 OFFSET ?4",
    )?;
    let rows = stmt.query_map(params![batch_id, status, limit, offset.max(0)], |r| {
        let cur: String = r.get(4)?;
        let tags: String = r.get(17)?;
        let splits: String = r.get(19)?;
        let dec: String = r.get(11)?;
        let match_id: Option<i64> = r.get(22)?;
        Ok((
            ImportRow {
                id: r.get(0)?,
                row_no: r.get(1)?,
                date: r.get(2)?,
                amount: Money::new(
                    Currency::new(&cur).map_err(|_| rusqlite::Error::InvalidQuery)?,
                    r.get(3)?,
                ),
                payee: r.get(5)?,
                memo: r.get(6)?,
                external_id: r.get(7)?,
                check_number: r.get(8)?,
                status: r.get(9)?,
                status_detail: r.get(10)?,
                decision: Decision::Skip,
                final_payee: r.get(12)?,
                category_id: r.get(13)?,
                category_name: r.get(14)?,
                transfer_account_id: r.get(15)?,
                transfer_account_name: r.get(16)?,
                tags: serde_json::from_str(&tags).unwrap_or_default(),
                classification: r.get(18)?,
                split_count: serde_json::from_str::<Vec<StoredSplit>>(&splits)
                    .map_or(0, |s| s.len()),
                rule_id: r.get(20)?,
                rule_name: r.get(21)?,
                matched: match match_id {
                    Some(entry_id) => Some(MatchInfo {
                        entry_id,
                        date: r.get::<_, Option<String>>(23)?.unwrap_or_default(),
                        payee: r.get(24)?,
                        memo: r.get::<_, Option<String>>(25)?.unwrap_or_default(),
                        kind: r.get::<_, Option<String>>(26)?.unwrap_or_default(),
                    }),
                    None => None,
                },
                entry_id: r.get(27)?,
            },
            dec,
        ))
    })?;
    let mut out = vec![];
    for x in rows {
        let (mut row, dec) = x?;
        row.decision = Decision::parse(&dec)?;
        out.push(row);
    }
    Ok(out)
}

// ---------------------------------------------------------------- editing a staged batch

fn require_staged(conn: &Connection, batch_id: i64) -> Result<()> {
    let st: Option<String> = conn
        .query_row(
            "SELECT status FROM import_batches WHERE id = ?1",
            [batch_id],
            |r| r.get(0),
        )
        .optional()?;
    match st.as_deref() {
        Some("staged") => Ok(()),
        Some(_) => Err(LedgerError::Protected(
            "this import has already been committed, rolled back or discarded".into(),
        )),
        None => Err(LedgerError::NotFound(format!("import #{batch_id}"))),
    }
}

/// Choose what happens to lines. Refuses choices that would break the ledger's
/// guarantees (e.g. importing a line whose transaction id is already posted).
pub fn set_decision(
    conn: &mut Connection,
    batch_id: i64,
    row_ids: &[i64],
    d: Decision,
) -> Result<usize> {
    require_staged(conn, batch_id)?;
    let tx = conn.transaction()?;
    let acct: i64 = tx.query_row(
        "SELECT account_id FROM import_batches WHERE id = ?1",
        [batch_id],
        |r| r.get(0),
    )?;
    let mut n = 0;
    for id in row_ids {
        let (status, ext, m): (String, Option<String>, Option<i64>) = tx
            .query_row(
                "SELECT status, external_id, match_entry_id FROM import_rows WHERE id = ?1 AND batch_id = ?2",
                params![id, batch_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| LedgerError::NotFound(format!("import line #{id}")))?;
        match d {
            Decision::Skip => {}
            Decision::Import => {
                if status == "wrong_currency" {
                    return invalid(
                        "a line in another currency cannot be imported into this account",
                    );
                }
                if let Some(e) = &ext {
                    let linked: i64 = tx.query_row(
                        "SELECT count(*) FROM import_links WHERE account_id = ?1 AND external_id = ?2 AND active = 1",
                        params![acct, e],
                        |r| r.get(0),
                    )?;
                    if linked > 0 {
                        return invalid("this transaction id is already in the ledger and cannot be imported twice");
                    }
                    let earlier_in_batch: i64 = tx.query_row(
                        "SELECT count(*) FROM import_rows WHERE batch_id = ?1 AND external_id = ?2 AND id <> ?3 AND decision = 'import'",
                        params![batch_id, e, id],
                        |r| r.get(0),
                    )?;
                    if earlier_in_batch > 0 {
                        return invalid(
                            "another line with the same transaction id is already set to import",
                        );
                    }
                }
            }
            Decision::Match => {
                if status != "possible_duplicate" || m.is_none() {
                    return invalid(
                        "only lines with a possible duplicate can be matched to an existing entry",
                    );
                }
            }
            Decision::Transfer => {
                if status != "transfer_candidate" || m.is_none() {
                    return invalid(
                        "only lines flagged as a possible transfer can be matched as one",
                    );
                }
            }
        }
        n += tx.execute(
            "UPDATE import_rows SET decision = ?3 WHERE id = ?1 AND batch_id = ?2",
            params![id, batch_id, d.as_str()],
        )?;
    }
    tx.commit()?;
    Ok(n)
}

#[derive(Debug, Clone, Deserialize)]
pub struct RowFields {
    pub payee: String,
    pub category_id: Option<AccountId>,
    pub transfer_account_id: Option<AccountId>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub classification: Classification,
}

/// Edit how a line will be recorded when imported as a new entry.
pub fn set_row_fields(conn: &Connection, batch_id: i64, row_id: i64, f: &RowFields) -> Result<()> {
    require_staged(conn, batch_id)?;
    let (amount, cur, acct): (i64, String, i64) = conn
        .query_row(
            "SELECT r.amount_minor, r.currency, b.account_id FROM import_rows r JOIN import_batches b ON b.id = r.batch_id
             WHERE r.id = ?1 AND r.batch_id = ?2",
            params![row_id, batch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| LedgerError::NotFound(format!("import line #{row_id}")))?;
    if f.payee.chars().count() > 200 {
        return invalid("payee must be at most 200 characters");
    }
    if f.category_id.is_some() && f.transfer_account_id.is_some() {
        return invalid("a line is either categorised or a transfer, not both");
    }
    if let Some(c) = f.category_id {
        let k = get_account(conn, c)?.kind;
        let want = if amount < 0 {
            AccountKind::Expense
        } else {
            AccountKind::Income
        };
        if k != want {
            return invalid(if amount < 0 {
                "money going out needs an expense category"
            } else {
                "money coming in needs an income category"
            });
        }
    }
    if let Some(t) = f.transfer_account_id {
        let a = get_account(conn, t)?;
        if !a.kind.is_real() || t == acct || a.currency.map(|c| c.code().to_string()) != Some(cur) {
            return invalid(
                "a transfer needs a different asset or liability account in the same currency",
            );
        }
    }
    if f.tags
        .iter()
        .any(|t| t.trim().is_empty() || t.chars().count() > 60)
    {
        return invalid("tags must be 1-60 characters");
    }
    // Editing a split line replaces its splits with the single chosen category.
    conn.execute(
        "UPDATE import_rows SET final_payee = ?3, category_id = ?4, transfer_account_id = ?5, tags_json = ?6,
             classification = ?7, splits_json = '[]' WHERE id = ?1 AND batch_id = ?2",
        params![
            row_id,
            batch_id,
            f.payee.trim(),
            f.category_id,
            f.transfer_account_id,
            serde_json::to_string(&f.tags).unwrap_or_else(|_| "[]".into()),
            f.classification.as_str()
        ],
    )?;
    Ok(())
}

pub fn set_category_bulk(
    conn: &mut Connection,
    batch_id: i64,
    row_ids: &[i64],
    category: Option<AccountId>,
) -> Result<usize> {
    require_staged(conn, batch_id)?;
    let tx = conn.transaction()?;
    let mut n = 0;
    for id in row_ids {
        let (payee, tags, class): (String, String, String) = tx
            .query_row(
                "SELECT final_payee, tags_json, classification FROM import_rows WHERE id = ?1 AND batch_id = ?2",
                params![id, batch_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| LedgerError::NotFound(format!("import line #{id}")))?;
        let f = RowFields {
            payee,
            category_id: category,
            transfer_account_id: None,
            tags: serde_json::from_str(&tags).unwrap_or_default(),
            classification: if class == "business" {
                Classification::Business
            } else {
                Classification::Personal
            },
        };
        set_row_fields(&tx, batch_id, *id, &f)?;
        n += 1;
    }
    tx.commit()?;
    Ok(n)
}

/// Throw away a staged batch. Staging rows are not ledger data.
pub fn discard(conn: &mut Connection, batch_id: i64) -> Result<()> {
    require_staged(conn, batch_id)?;
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM import_rows WHERE batch_id = ?1", [batch_id])?;
    tx.execute(
        "UPDATE import_batches SET status = 'discarded' WHERE id = ?1",
        [batch_id],
    )?;
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------- commit

#[derive(Debug, Clone, Default, Serialize)]
pub struct CommitResult {
    pub imported: i64,
    pub matched: i64,
    pub transferred: i64,
    pub skipped: i64,
    /// Lines flagged as a possible transfer that were imported as ordinary entries.
    pub unresolved_transfer_candidates: i64,
}

struct RowRec {
    id: i64,
    row_no: i64,
    date: String,
    minor: i64,
    cur: String,
    memo: String,
    ext: Option<String>,
    check: String,
    fp: String,
    status: String,
    decision: Decision,
    final_payee: String,
    category: Option<i64>,
    transfer: Option<i64>,
    tags: Vec<String>,
    class: Classification,
    splits: Vec<StoredSplit>,
    match_entry: Option<i64>,
}

fn load_rows(tx: &Connection, batch_id: i64) -> Result<Vec<RowRec>> {
    let mut stmt = tx.prepare(
        "SELECT id, row_no, date, amount_minor, currency, memo, external_id, check_number, fingerprint, status, decision,
                final_payee, category_id, transfer_account_id, tags_json, classification, splits_json, match_entry_id
         FROM import_rows WHERE batch_id = ?1 ORDER BY row_no",
    )?;
    let raw = stmt
        .query_map([batch_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, String>(10)?,
                r.get::<_, String>(11)?,
                r.get::<_, Option<i64>>(12)?,
                r.get::<_, Option<i64>>(13)?,
                r.get::<_, String>(14)?,
                r.get::<_, String>(15)?,
                r.get::<_, String>(16)?,
                r.get::<_, Option<i64>>(17)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    raw.into_iter()
        .map(|t| {
            Ok(RowRec {
                id: t.0,
                row_no: t.1,
                date: t.2,
                minor: t.3,
                cur: t.4,
                memo: t.5,
                ext: t.6,
                check: t.7,
                fp: t.8,
                status: t.9,
                decision: Decision::parse(&t.10)?,
                final_payee: t.11,
                category: t.12,
                transfer: t.13,
                tags: serde_json::from_str(&t.14).unwrap_or_default(),
                class: if t.15 == "business" {
                    Classification::Business
                } else {
                    Classification::Personal
                },
                splits: serde_json::from_str(&t.16).unwrap_or_default(),
                match_entry: t.17,
            })
        })
        .collect()
}

fn add_link(tx: &Connection, acct: i64, entry: i64, batch: i64, r: &RowRec) -> Result<()> {
    tx.execute(
        "INSERT INTO import_links (account_id, entry_id, batch_id, external_id, fingerprint, date, amount_minor)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![acct, entry, batch, r.ext, r.fp, r.date, r.minor],
    )?;
    Ok(())
}

fn commit_row(
    tx: &rusqlite::Transaction,
    batch_id: i64,
    acct: i64,
    r: &RowRec,
    res: &mut CommitResult,
) -> Result<()> {
    let cur = Currency::new(&r.cur)?;
    let abs = Money::new(
        cur,
        r.minor
            .checked_abs()
            .ok_or_else(|| LedgerError::Validation("amount out of range".into()))?,
    );
    let meta = Meta {
        date: r.date.clone(),
        posted_date: None,
        payee: (!r.final_payee.trim().is_empty()).then(|| r.final_payee.clone()),
        memo: r.memo.clone(),
        reference: r.check.clone(),
        tags: r.tags.clone(),
        classification: r.class,
        status: Status::Cleared,
    };
    match r.decision {
        Decision::Skip => res.skipped += 1,
        Decision::Import => {
            if let Some(e) = &r.ext {
                let linked: i64 = tx.query_row(
                    "SELECT count(*) FROM import_links WHERE account_id = ?1 AND external_id = ?2 AND active = 1",
                    params![acct, e],
                    |r| r.get(0),
                )?;
                if linked > 0 {
                    return invalid("transaction id was imported by another batch after this one was staged; discard and stage the file again");
                }
            }
            let entry_id = if let Some(other) = r.transfer {
                let (from, to) = if r.minor < 0 {
                    (acct, other)
                } else {
                    (other, acct)
                };
                let e = build_transfer(
                    tx,
                    &TransferTx {
                        meta,
                        from_account: from,
                        to_account: to,
                        amount: abs,
                    },
                )?;
                let id = post_entry_tx(tx, &e)?;
                // The other account's statement has not confirmed its side yet.
                tx.execute(
                    "UPDATE postings SET status = 'pending' WHERE entry_id = ?1 AND account_id = ?2",
                    params![id, other],
                )?;
                id
            } else {
                let (kind, fallback) = if r.minor < 0 {
                    (EntryKind::Expense, system_account(tx, "uncategorized")?)
                } else {
                    (
                        EntryKind::Income,
                        system_account(tx, "uncategorized_income")?,
                    )
                };
                let splits: Vec<Split> = if r.splits.is_empty() {
                    vec![Split {
                        category_id: r.category.unwrap_or(fallback),
                        amount: abs,
                        memo: String::new(),
                    }]
                } else {
                    r.splits
                        .iter()
                        .map(|s| Split {
                            category_id: s.category_id,
                            amount: Money::new(cur, s.amount_minor),
                            memo: s.memo.clone(),
                        })
                        .collect()
                };
                // Money back into an expense category is a refund, never income.
                let kind = if kind == EntryKind::Income
                    && splits.first().is_some_and(|s| {
                        crate::accounts::get_account(tx, s.category_id)
                            .is_ok_and(|a| a.kind == AccountKind::Expense)
                    }) {
                    EntryKind::Refund
                } else {
                    kind
                };
                let e = build_categorized(
                    tx,
                    &CategorizedTx {
                        meta,
                        account_id: acct,
                        splits,
                    },
                    kind,
                )?;
                post_entry_tx(tx, &e)?
            };
            add_link(tx, acct, entry_id, batch_id, r)?;
            tx.execute(
                "UPDATE import_rows SET entry_id = ?2 WHERE id = ?1",
                params![r.id, entry_id],
            )?;
            res.imported += 1;
            if r.status == "transfer_candidate" {
                res.unresolved_transfer_candidates += 1;
            }
        }
        Decision::Match => {
            let entry = r
                .match_entry
                .ok_or_else(|| LedgerError::Validation("no entry to match".into()))?;
            let voided: bool = tx.query_row(
                "SELECT voided_by_entry_id IS NOT NULL FROM journal_entries WHERE id = ?1",
                [entry],
                |x| x.get(0),
            )?;
            let linked: i64 = tx.query_row(
                "SELECT count(*) FROM import_links WHERE entry_id = ?1 AND account_id = ?2 AND active = 1",
                params![entry, acct],
                |x| x.get(0),
            )?;
            if voided || linked > 0 {
                return invalid("the entry this line was matched to changed after staging; discard and stage the file again");
            }
            let (pid, prev): (i64, String) = tx
                .query_row(
                    "SELECT id, status FROM postings WHERE entry_id = ?1 AND account_id = ?2 AND amount_minor = ?3 ORDER BY id LIMIT 1",
                    params![entry, acct, r.minor],
                    |x| Ok((x.get(0)?, x.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| LedgerError::Validation("the matched entry no longer has this amount on this account".into()))?;
            if prev == "pending" {
                tx.execute(
                    "UPDATE postings SET status = 'cleared' WHERE id = ?1",
                    [pid],
                )?;
            }
            add_link(tx, acct, entry, batch_id, r)?;
            tx.execute(
                "UPDATE import_rows SET entry_id = ?2, undo_json = ?3 WHERE id = ?1",
                params![
                    r.id,
                    entry,
                    serde_json::json!({"posting_id": pid, "prev_status": prev}).to_string()
                ],
            )?;
            res.matched += 1;
        }
        Decision::Transfer => {
            let entry = r
                .match_entry
                .ok_or_else(|| LedgerError::Validation("no entry to convert".into()))?;
            let cand = crate::journal::get_entry(tx, entry)?;
            let other = cand
                .postings
                .iter()
                .find(|p| p.account_id != acct && p.amount.minor() == -r.minor && p.amount.currency() == cur)
                .ok_or_else(|| LedgerError::Validation("the entry to convert no longer mirrors this line; discard and stage the file again".into()))?;
            if cand.voided || cand.postings.len() != 2 || other.status == Status::Reconciled {
                return invalid(
                    "the entry to convert changed after staging; discard and stage the file again",
                );
            }
            let (from, to) = if r.minor < 0 {
                (acct, other.account_id)
            } else {
                (other.account_id, acct)
            };
            let st_of = |id: i64| {
                if id == acct {
                    Status::Cleared
                } else {
                    other.status
                }
            };
            let new = NewEntry {
                date: cand.date.clone(),
                posted_date: cand.posted_date.clone(),
                kind: EntryKind::Transfer,
                payee: cand.payee.clone(),
                memo: cand.memo.clone(),
                reference: cand.reference.clone(),
                exchange_rate: None,
                classification: if cand.classification == "business" {
                    Classification::Business
                } else {
                    Classification::Personal
                },
                tags: cand.tags.clone(),
                postings: vec![
                    NewPosting {
                        account_id: from,
                        amount: abs.checked_neg()?,
                        memo: String::new(),
                        status: st_of(from),
                    },
                    NewPosting {
                        account_id: to,
                        amount: abs,
                        memo: String::new(),
                        status: st_of(to),
                    },
                ],
            };
            let snap = snapshot_of(tx, entry)?;
            replace_entry_tx(tx, entry, &new, "import: matched as a transfer")?;
            let rev: i64 = tx.query_row(
                "SELECT revision FROM journal_entries WHERE id = ?1",
                [entry],
                |x| x.get(0),
            )?;
            add_link(tx, acct, entry, batch_id, r)?;
            tx.execute(
                "UPDATE import_rows SET entry_id = ?2, undo_json = ?3 WHERE id = ?1",
                params![
                    r.id,
                    entry,
                    serde_json::json!({"snapshot": snap, "revision_after": rev}).to_string()
                ],
            )?;
            res.transferred += 1;
        }
    }
    Ok(())
}

/// Post every line set to import/match/transfer, atomically. Any failure rolls
/// the whole batch back and nothing is written.
pub fn commit(conn: &mut Connection, batch_id: i64) -> Result<CommitResult> {
    require_staged(conn, batch_id)?;
    let tx = conn.transaction()?;
    let acct: i64 = tx.query_row(
        "SELECT account_id FROM import_batches WHERE id = ?1",
        [batch_id],
        |r| r.get(0),
    )?;
    let rows = load_rows(&tx, batch_id)?;
    let mut res = CommitResult::default();
    for r in &rows {
        commit_row(&tx, batch_id, acct, r, &mut res).map_err(|e| match e {
            LedgerError::Validation(m) => {
                LedgerError::Validation(format!("line {}: {m}", r.row_no))
            }
            LedgerError::Protected(m) => LedgerError::Protected(format!("line {}: {m}", r.row_no)),
            other => other,
        })?;
    }
    let now = now_rfc3339();
    tx.execute(
        "UPDATE import_batches SET status = 'committed', committed_at = ?2 WHERE id = ?1",
        params![batch_id, now],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'import_committed', ?2)",
        params![
            now,
            format!(
                "batch #{batch_id}: {} imported, {} matched, {} transfers, {} skipped",
                res.imported, res.matched, res.transferred, res.skipped
            )
        ],
    )?;
    tx.commit()?;
    Ok(res)
}

// ---------------------------------------------------------------- rollback

#[derive(Debug, Clone, Default, Serialize)]
pub struct RollbackResult {
    pub voided: i64,
    pub unlinked: i64,
    pub restored: i64,
}

/// Undo a committed import. Entries it created are voided with reversal
/// entries (never deleted); matched entries are un-linked and their status
/// restored; converted transfers go back to their previous form. Refused if
/// anything it touched has been reconciled, edited since, or relied on by a
/// later import, and then nothing at all is changed.
pub fn rollback(conn: &mut Connection, batch_id: i64, reason: &str) -> Result<RollbackResult> {
    let reason = reason.trim();
    if reason.is_empty() {
        return invalid("give a reason for rolling back; it is recorded in the audit log");
    }
    let status: Option<String> = conn
        .query_row(
            "SELECT status FROM import_batches WHERE id = ?1",
            [batch_id],
            |r| r.get(0),
        )
        .optional()?;
    match status.as_deref() {
        Some("committed") => {}
        Some(_) => return invalid("only a committed import can be rolled back"),
        None => return Err(LedgerError::NotFound(format!("import #{batch_id}"))),
    }
    let tx = conn.transaction()?;
    let dependants: i64 = tx.query_row(
        "SELECT count(*) FROM import_links o WHERE o.batch_id > ?1 AND o.active = 1
           AND o.entry_id IN (SELECT entry_id FROM import_links WHERE batch_id = ?1)",
        [batch_id],
        |r| r.get(0),
    )?;
    if dependants > 0 {
        return Err(LedgerError::Protected(
            "a later import matched against transactions from this one; roll that import back first".into(),
        ));
    }
    let mut stmt = tx.prepare(
        "SELECT id, row_no, decision, entry_id, undo_json FROM import_rows
         WHERE batch_id = ?1 AND entry_id IS NOT NULL ORDER BY row_no DESC",
    )?;
    let rows: Vec<(i64, i64, String, i64, Option<String>)> = stmt
        .query_map([batch_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    drop(stmt);
    let mut res = RollbackResult::default();
    let why = format!("import #{batch_id} rolled back: {reason}");
    for (_id, row_no, decision, entry, undo) in rows {
        let voided: bool = tx.query_row(
            "SELECT voided_by_entry_id IS NOT NULL FROM journal_entries WHERE id = ?1",
            [entry],
            |r| r.get(0),
        )?;
        let ctx = |e: LedgerError| match e {
            LedgerError::Protected(m) => LedgerError::Protected(format!("line {row_no}: {m}")),
            other => other,
        };
        match decision.as_str() {
            "import" => {
                if !voided {
                    void_entry_tx(&tx, entry, &why).map_err(ctx)?;
                    res.voided += 1;
                }
            }
            "match" => {
                let u: serde_json::Value =
                    serde_json::from_str(undo.as_deref().unwrap_or("{}")).unwrap_or_default();
                if let (Some(pid), Some("pending")) = (
                    u.get("posting_id").and_then(|v| v.as_i64()),
                    u.get("prev_status").and_then(|v| v.as_str()),
                ) {
                    tx.execute("UPDATE postings SET status = 'pending' WHERE id = ?1 AND status = 'cleared'", [pid])?;
                    res.restored += 1;
                }
            }
            "transfer" => {
                if voided {
                    continue;
                }
                let u: serde_json::Value =
                    serde_json::from_str(undo.as_deref().unwrap_or("{}")).unwrap_or_default();
                let snap = u
                    .get("snapshot")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| LedgerError::Validation("missing undo data".into()))?;
                let rev_after = u
                    .get("revision_after")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(-1);
                let now_rev: i64 = tx.query_row(
                    "SELECT revision FROM journal_entries WHERE id = ?1",
                    [entry],
                    |r| r.get(0),
                )?;
                if now_rev != rev_after {
                    return Err(LedgerError::Protected(format!(
                        "line {row_no}: the transfer was edited after the import; change it back manually before rolling back"
                    )));
                }
                replace_entry_tx(&tx, entry, &entry_from_snapshot(snap)?, &why).map_err(ctx)?;
                res.restored += 1;
            }
            _ => {}
        }
    }
    res.unlinked = i64::try_from(tx.execute(
        "UPDATE import_links SET active = 0 WHERE batch_id = ?1 AND active = 1",
        [batch_id],
    )?)
    .unwrap_or(0);
    let now = now_rfc3339();
    tx.execute(
        "UPDATE import_batches SET status = 'rolled_back', rolled_back_at = ?2, rollback_reason = ?3 WHERE id = ?1",
        params![batch_id, now, reason],
    )?;
    tx.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, 'import_rolled_back', ?2)",
        params![
            now,
            format!(
                "batch #{batch_id}: {} voided, {} restored. Reason: {reason}",
                res.voided, res.restored
            )
        ],
    )?;
    tx.commit()?;
    Ok(res)
}

// ---------------------------------------------------------------- saved CSV mappings

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub mapping: serde_json::Value,
}

pub fn save_profile(conn: &Connection, name: &str, mapping: &importers::CsvMapping) -> Result<i64> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 80 {
        return invalid("profile name must be 1-80 characters");
    }
    let json =
        serde_json::to_string(mapping).map_err(|e| LedgerError::Validation(e.to_string()))?;
    conn.execute(
        "INSERT INTO import_profiles (name, mapping_json, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(name) DO UPDATE SET mapping_json = excluded.mapping_json",
        params![n, json, now_rfc3339()],
    )?;
    Ok(
        conn.query_row("SELECT id FROM import_profiles WHERE name = ?1", [n], |r| {
            r.get(0)
        })?,
    )
}

pub fn list_profiles(conn: &Connection) -> Result<Vec<Profile>> {
    let mut stmt =
        conn.prepare("SELECT id, name, mapping_json FROM import_profiles ORDER BY name")?;
    let rows = stmt
        .query_map([], |r| {
            let m: String = r.get(2)?;
            Ok(Profile {
                id: r.get(0)?,
                name: r.get(1)?,
                mapping: serde_json::from_str(&m).unwrap_or_default(),
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

pub fn delete_profile(conn: &Connection, id: i64) -> Result<()> {
    if conn.execute("DELETE FROM import_profiles WHERE id = ?1", [id])? == 0 {
        return Err(LedgerError::NotFound(format!("profile #{id}")));
    }
    Ok(())
}

/// Convenience for callers that only have a format name.
pub fn format_name(f: Format) -> &'static str {
    f.as_str()
}
