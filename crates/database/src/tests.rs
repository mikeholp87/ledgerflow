use super::*;
use crate::migrate::Migration;
use finance_core::Currency;
use std::path::PathBuf;

fn init(name: &str) -> WorkspaceInit {
    WorkspaceInit {
        name: name.into(),
        reporting_currency: Currency::new("USD").unwrap(),
        country: "US".into(),
        date_format: "YYYY-MM-DD".into(),
        fiscal_year_start_month: 1,
        budgeting_method: "category".into(),
        is_demo: false,
    }
}
fn pw(s: &str) -> Passphrase {
    Passphrase::new(s).unwrap()
}
fn new_vault(dir: &tempfile::TempDir) -> (PathBuf, Vault) {
    let p = dir.path().join("test.lfvault");
    let v = Vault::create(&p, &pw("correct horse battery"), &init("Test")).unwrap();
    (p, v)
}

#[test]
fn create_reopen_and_file_is_encrypted() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    v.conn()
        .execute("INSERT INTO tags (name) VALUES ('keep')", [])
        .unwrap();
    drop(v);
    let raw = std::fs::read(&p).unwrap();
    assert!(
        !raw.starts_with(b"SQLite format 3"),
        "header must not be plaintext"
    );
    assert!(!String::from_utf8_lossy(&raw).contains("keep"));
    let v = Vault::open(&p, &pw("correct horse battery")).unwrap();
    let n: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
    let name: String = v
        .conn()
        .query_row("SELECT name FROM workspace", [], |r| r.get(0))
        .unwrap();
    assert_eq!(name, "Test");
    v.integrity_check().unwrap();
}

#[test]
fn wrong_and_weak_passphrases() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    drop(v);
    let before = std::fs::read(&p).unwrap();
    assert!(matches!(
        Vault::open(&p, &Passphrase::unchecked("wrong passphrase!!")),
        Err(DbError::WrongPassphrase)
    ));
    assert_eq!(
        before,
        std::fs::read(&p).unwrap(),
        "failed unlock must not modify the vault"
    );
    assert!(matches!(
        Passphrase::new("short"),
        Err(DbError::WeakPassphrase(_))
    ));
}

#[test]
fn passphrase_with_quotes_and_unicode() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("q.lfvault");
    let pass = pw("it's \"quoted\"; DROP TABLE x; -- ünï€");
    drop(Vault::create(&p, &pass, &init("Q")).unwrap());
    Vault::open(&p, &pass).unwrap();
}

#[test]
fn single_instance_lock_and_no_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    assert!(matches!(
        Vault::open(&p, &pw("correct horse battery")),
        Err(DbError::AlreadyOpen)
    ));
    drop(v);
    Vault::open(&p, &pw("correct horse battery")).unwrap();
    assert!(matches!(
        Vault::create(&p, &pw("another long passphrase"), &init("X")),
        Err(DbError::AlreadyExists(_))
    ));
    // original still opens with original passphrase
    Vault::open(&p, &pw("correct horse battery")).unwrap();
}

#[test]
fn rekey_changes_key() {
    let d = tempfile::tempdir().unwrap();
    let (p, mut v) = new_vault(&d);
    v.conn()
        .execute("INSERT INTO tags (name) VALUES ('t')", [])
        .unwrap();
    v.change_passphrase(&pw("a brand new passphrase")).unwrap();
    drop(v);
    assert!(matches!(
        Vault::open(&p, &pw("correct horse battery")),
        Err(DbError::WrongPassphrase)
    ));
    let v = Vault::open(&p, &pw("a brand new passphrase")).unwrap();
    let n: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn foreign_keys_and_triggers_enforced() {
    let d = tempfile::tempdir().unwrap();
    let (_p, v) = new_vault(&d);
    let c = v.conn();
    // FK: posting to non-existent entry/account
    assert!(c
        .execute(
            "INSERT INTO postings (entry_id, account_id, amount_minor, currency) VALUES (99, 99, 5, 'USD')",
            []
        )
        .is_err());
    c.execute_batch(
        "INSERT INTO accounts (uuid, kind, subtype, name, currency, created_at) VALUES ('a','asset','checking','Chk','USD','t');
         INSERT INTO journal_entries (uuid, entry_date, kind, created_at, updated_at) VALUES ('e','2026-01-01','income','t','t');",
    )
    .unwrap();
    // currency mismatch
    let e = c
        .execute("INSERT INTO postings (entry_id, account_id, amount_minor, currency) VALUES (1,1,100,'THB')", [])
        .unwrap_err();
    assert!(e.to_string().contains("currency"), "{e}");
    // zero amount rejected
    assert!(c
        .execute("INSERT INTO postings (entry_id, account_id, amount_minor, currency) VALUES (1,1,0,'USD')", [])
        .is_err());
    // bad date format rejected
    assert!(c
        .execute("INSERT INTO journal_entries (uuid, entry_date, kind, created_at, updated_at) VALUES ('e2','01/02/2026','income','t','t')", [])
        .is_err());
    // reconciled posting is protected
    c.execute("INSERT INTO postings (entry_id, account_id, amount_minor, currency, status) VALUES (1,1,100,'USD','reconciled')", []).unwrap();
    assert!(c.execute("DELETE FROM postings WHERE id = 1", []).is_err());
    assert!(c
        .execute("UPDATE postings SET amount_minor = 5 WHERE id = 1", [])
        .is_err());
    // revisions are append-only
    c.execute("INSERT INTO transaction_revisions (entry_id, revision, snapshot, created_at) VALUES (1,1,'{}','t')", []).unwrap();
    assert!(c.execute("DELETE FROM transaction_revisions", []).is_err());
    assert!(c
        .execute("UPDATE transaction_revisions SET snapshot = 'x'", [])
        .is_err());
}

#[test]
fn backup_restore_roundtrip_and_tamper_detection() {
    let d = tempfile::tempdir().unwrap();
    let (_p, v) = new_vault(&d);
    v.conn()
        .execute("INSERT INTO tags (name) VALUES ('survives')", [])
        .unwrap();
    let bk = d.path().join("backups").join("b1.lfbackup");
    let info = v.create_backup(&bk).unwrap();
    assert_eq!(info.manifest.schema_version, 9);
    assert!(
        matches!(v.create_backup(&bk), Err(DbError::AlreadyExists(_))),
        "never overwrite a backup"
    );

    let prev = preview_backup(&bk, &pw("correct horse battery")).unwrap();
    assert_eq!(prev.workspace_name, "Test");
    assert!(matches!(
        preview_backup(&bk, &Passphrase::unchecked("nope nope nope nope")),
        Err(DbError::WrongPassphrase)
    ));

    let dest = d.path().join("restored.lfvault");
    restore_backup(&bk, &pw("correct horse battery"), &dest, false).unwrap();
    let r = Vault::open(&dest, &pw("correct horse battery")).unwrap();
    let t: String = r
        .conn()
        .query_row("SELECT name FROM tags", [], |x| x.get(0))
        .unwrap();
    assert_eq!(t, "survives");
    drop(r);

    // destination protection
    assert!(matches!(
        restore_backup(&bk, &pw("correct horse battery"), &dest, false),
        Err(DbError::DestinationExists(_))
    ));
    restore_backup(&bk, &pw("correct horse battery"), &dest, true).unwrap();
    let aside = std::fs::read_dir(d.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".pre-restore-"))
        .count();
    assert_eq!(aside, 1, "previous vault must be kept, not deleted");

    // tamper: flip one byte in the middle of the archive
    let mut bytes = std::fs::read(&bk).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xFF;
    let bad = d.path().join("bad.lfbackup");
    std::fs::write(&bad, bytes).unwrap();
    let dest2 = d.path().join("never.lfvault");
    assert!(restore_backup(&bad, &pw("correct horse battery"), &dest2, false).is_err());
    assert!(!dest2.exists(), "failed restore must leave nothing behind");
    // garbage file
    std::fs::write(&bad, b"not a zip").unwrap();
    assert!(matches!(
        restore_backup(&bad, &pw("correct horse battery"), &dest2, false),
        Err(DbError::BackupInvalid(_))
    ));
}

const M2_OK: Migration = Migration {
    version: 10,
    name: "add_col",
    sql: "ALTER TABLE tags ADD COLUMN note TEXT NOT NULL DEFAULT '';",
};
const M2_BAD: Migration = Migration {
    version: 10,
    name: "bad",
    sql: "ALTER TABLE tags ADD COLUMN ok TEXT; ALTER TABLE nonexistent ADD COLUMN x TEXT;",
};

fn with_m1(extra: Migration) -> Vec<Migration> {
    let mut v: Vec<Migration> = crate::migrate::MIGRATIONS
        .iter()
        .map(|m| Migration {
            version: m.version,
            name: m.name,
            sql: m.sql,
        })
        .collect();
    v.push(extra);
    v
}

#[test]
fn migration_makes_backup_first_then_applies() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    drop(v);
    let list = with_m1(M2_OK);
    let v = Vault::open_with(&p, &pw("correct horse battery"), &list).unwrap();
    v.conn()
        .execute("INSERT INTO tags (name, note) VALUES ('a','n')", [])
        .unwrap();
    let mut b = p.as_os_str().to_owned();
    b.push(".pre-migration-v9.lfbackup");
    assert!(PathBuf::from(b).exists(), "pre-migration backup must exist");
}

#[test]
fn failed_migration_leaves_db_untouched() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    drop(v);
    let list = with_m1(M2_BAD);
    assert!(Vault::open_with(&p, &pw("correct horse battery"), &list).is_err());
    let v = Vault::open(&p, &pw("correct horse battery")).unwrap();
    // partial ALTER rolled back; DB still at v1 and usable
    assert!(v.conn().prepare("SELECT ok FROM tags").is_err());
    assert_eq!(crate::migrate::current_version(v.conn()).unwrap(), 9);
}

#[test]
fn newer_schema_and_tampered_migration_refused() {
    let d = tempfile::tempdir().unwrap();
    let (p, v) = new_vault(&d);
    drop(v);
    // DB at v10 opened by an "old app" that only knows v9
    let list2 = with_m1(M2_OK);
    drop(Vault::open_with(&p, &pw("correct horse battery"), &list2).unwrap());
    assert!(matches!(
        Vault::open(&p, &pw("correct horse battery")),
        Err(DbError::NewerSchema { db: 10, app: 9 })
    ));
    // tampered v1 text
    let tampered = vec![
        Migration {
            version: 1,
            name: "core",
            sql: "-- edited\nCREATE TABLE z(x);",
        },
        Migration {
            version: 2,
            name: "planning",
            sql: crate::migrate::MIGRATIONS[1].sql,
        },
        Migration {
            version: 3,
            name: "imports",
            sql: crate::migrate::MIGRATIONS[2].sql,
        },
        Migration {
            version: 4,
            name: "loans",
            sql: crate::migrate::MIGRATIONS[3].sql,
        },
        Migration {
            version: 5,
            name: "valuations",
            sql: crate::migrate::MIGRATIONS[4].sql,
        },
        Migration {
            version: 6,
            name: "investments",
            sql: crate::migrate::MIGRATIONS[5].sql,
        },
        Migration {
            version: 7,
            name: "retirement",
            sql: crate::migrate::MIGRATIONS[6].sql,
        },
        Migration {
            version: 8,
            name: "business",
            sql: crate::migrate::MIGRATIONS[7].sql,
        },
        Migration {
            version: 9,
            name: "tax_labels",
            sql: crate::migrate::MIGRATIONS[8].sql,
        },
        Migration {
            version: 10,
            name: "add_col",
            sql: M2_OK.sql,
        },
    ];
    assert!(matches!(
        Vault::open_with(&p, &pw("correct horse battery"), &tampered),
        Err(DbError::ChecksumMismatch(1))
    ));
}

#[test]
fn prune_keeps_newest_and_ignores_foreign_files() {
    let d = tempfile::tempdir().unwrap();
    for n in [
        "ledgerflow-2026-01-01-000001.lfbackup",
        "ledgerflow-2026-01-02-000001.lfbackup",
        "ledgerflow-2026-01-03-000001.lfbackup",
        "my-own-file.lfbackup",
        "notes.txt",
    ] {
        std::fs::write(d.path().join(n), b"x").unwrap();
    }
    assert_eq!(prune_backups(d.path(), 2).unwrap(), 1);
    assert!(!d
        .path()
        .join("ledgerflow-2026-01-01-000001.lfbackup")
        .exists());
    assert!(d
        .path()
        .join("ledgerflow-2026-01-03-000001.lfbackup")
        .exists());
    assert!(
        d.path().join("my-own-file.lfbackup").exists(),
        "never touch files we did not name"
    );
    assert!(d.path().join("notes.txt").exists());
    let name = backup_file_name();
    assert!(
        name.starts_with("ledgerflow-20") && name.ends_with(".lfbackup"),
        "{name}"
    );
}

#[test]
fn v1_vault_upgrades_to_current_schema_keeping_data_and_a_backup() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("old.lfvault");
    let pass = pw("correct horse battery");
    {
        // build a genuine schema-v1 vault (as shipped by the first release)
        let mut conn = crate::vault::open_connection(&p, &pass, true).unwrap();
        crate::migrate::run(&mut conn, &crate::migrate::MIGRATIONS[..1], &now_rfc3339()).unwrap();
        conn.execute(
            "INSERT INTO currencies (code, exponent) VALUES ('USD', 2)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO workspace (id, uuid, name, reporting_currency, created_at) VALUES (1, 'u', 'Old vault', 'USD', 't')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO tags (name) VALUES ('survives upgrade')", [])
            .unwrap();
        assert_eq!(crate::migrate::current_version(&conn).unwrap(), 1);
    }
    let v = Vault::open(&p, &pw("correct horse battery")).unwrap();
    assert_eq!(crate::migrate::current_version(v.conn()).unwrap(), 9);
    let t: String = v
        .conn()
        .query_row("SELECT name FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!(t, "survives upgrade");
    for table in [
        "budgets",
        "budget_allocations",
        "recurring_schedules",
        "scheduled_occurrences",
        "savings_goals",
        "goal_allocations",
        "reconciliations",
        "reconciliation_items",
        "saved_reports",
        "import_batches",
        "import_rows",
        "import_links",
        "import_profiles",
        "transaction_rules",
        "loan_terms",
        "account_valuations",
        "securities",
        "security_prices",
        "holdings",
        "investment_txns",
        "investment_lots",
        "lot_disposals",
        "retirement_scenarios",
        "clients",
        "tax_rates",
        "invoices",
        "invoice_lines",
        "invoice_payments",
        "category_tax_labels",
    ] {
        let n: i64 = v
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
    let profile_rows: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM business_profile", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        profile_rows, 1,
        "the business profile starts with its single default row"
    );
    v.integrity_check().unwrap();
    // the safety backup written before migrating is a valid v1 snapshot
    let mut b = p.as_os_str().to_owned();
    b.push(".pre-migration-v1.lfbackup");
    let prev = preview_backup(&PathBuf::from(b), &pass).unwrap();
    assert_eq!(
        (prev.workspace_name.as_str(), prev.manifest.schema_version),
        ("Old vault", 1)
    );
}

/// Many threads creating and reopening vaults at once must all succeed (SQLCipher's lazy
/// crypto set-up used to race when several threads made their first keyed connection together).
#[test]
fn concurrent_vault_creation_and_open_all_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let handles: Vec<_> = (0..16)
        .map(|i| {
            let p = dir.path().join(format!("v{i}.lfvault"));
            std::thread::spawn(move || {
                let v =
                    Vault::create(&p, &pw("correct horse battery"), &init("Concurrent")).unwrap();
                drop(v);
                Vault::open(&p, &pw("correct horse battery")).unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}
