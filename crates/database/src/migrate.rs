use crate::error::{DbError, Result};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Forward-only, append-only list. Never edit an applied migration.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "core",
        sql: include_str!("../migrations/0001_core.sql"),
    },
    Migration {
        version: 2,
        name: "planning",
        sql: include_str!("../migrations/0002_planning.sql"),
    },
    Migration {
        version: 3,
        name: "imports",
        sql: include_str!("../migrations/0003_imports.sql"),
    },
    Migration {
        version: 4,
        name: "loans",
        sql: include_str!("../migrations/0004_loans.sql"),
    },
    Migration {
        version: 5,
        name: "valuations",
        sql: include_str!("../migrations/0005_valuations.sql"),
    },
    Migration {
        version: 6,
        name: "investments",
        sql: include_str!("../migrations/0006_investments.sql"),
    },
    Migration {
        version: 7,
        name: "retirement",
        sql: include_str!("../migrations/0007_retirement.sql"),
    },
    Migration {
        version: 8,
        name: "business",
        sql: include_str!("../migrations/0008_business.sql"),
    },
    Migration {
        version: 9,
        name: "tax_labels",
        sql: include_str!("../migrations/0009_tax_labels.sql"),
    },
];

pub fn latest_version(list: &[Migration]) -> i64 {
    list.iter().map(|m| m.version).max().unwrap_or(0)
}

fn checksum(sql: &str) -> String {
    Sha256::digest(sql.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ensure_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            name       TEXT NOT NULL,
            checksum   TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;
    Ok(())
}

/// Current applied schema version (0 for a brand-new database).
pub fn current_version(conn: &Connection) -> Result<i64> {
    ensure_table(conn)?;
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?)
}

/// Validates applied history and returns the number of pending migrations.
pub fn pending(conn: &Connection, list: &[Migration]) -> Result<usize> {
    let current = current_version(conn)?;
    let latest = latest_version(list);
    if current > latest {
        return Err(DbError::NewerSchema {
            db: current,
            app: latest,
        });
    }
    let mut stmt = conn.prepare("SELECT version, checksum FROM schema_migrations")?;
    let applied: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (v, sum) in applied {
        let known = list.iter().find(|m| m.version == v);
        if known.map(|m| checksum(m.sql)) != Some(sum) {
            return Err(DbError::ChecksumMismatch(v));
        }
    }
    Ok(list.iter().filter(|m| m.version > current).count())
}

/// Applies pending migrations, each in its own transaction. A failure rolls
/// that migration back and leaves the database untouched; it is never recreated.
pub fn run(conn: &mut Connection, list: &[Migration], now: &str) -> Result<()> {
    pending(conn, list)?;
    let current = current_version(conn)?;
    let mut todo: Vec<&Migration> = list.iter().filter(|m| m.version > current).collect();
    todo.sort_by_key(|m| m.version);
    for m in todo {
        let tx = conn.transaction()?;
        tx.execute_batch(m.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
            (m.version, m.name, checksum(m.sql), now),
        )?;
        tx.commit()?;
    }
    Ok(())
}
