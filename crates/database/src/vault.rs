use crate::error::{DbError, Result};
use crate::migrate::{self, Migration, MIGRATIONS};
use finance_core::Currency;
use rusqlite::{Connection, OpenFlags};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zeroize::Zeroizing;

pub const MIN_PASSPHRASE_LEN: usize = 12;

/// Passphrase held in zeroizing memory. Never logged or serialized.
#[derive(Clone)]
pub struct Passphrase(Zeroizing<String>);

impl Passphrase {
    /// For creating/changing: enforces the minimum length.
    pub fn new(s: impl Into<String>) -> Result<Self> {
        let s: String = s.into();
        if s.chars().count() < MIN_PASSPHRASE_LEN {
            return Err(DbError::WeakPassphrase(MIN_PASSPHRASE_LEN));
        }
        Ok(Self(Zeroizing::new(s)))
    }
    /// For unlocking an existing vault: no policy check, so old vaults always open.
    pub fn unchecked(s: impl Into<String>) -> Self {
        Self(Zeroizing::new(s.into()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Passphrase(***)")
    }
}

pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

#[derive(Debug, Clone)]
pub struct WorkspaceInit {
    pub name: String,
    pub reporting_currency: Currency,
    pub country: String,
    pub date_format: String,
    pub fiscal_year_start_month: u8,
    pub budgeting_method: String,
    pub is_demo: bool,
}

/// An unlocked vault. Dropping it closes the connection, releases the
/// single-instance lock and zeroizes the passphrase (i.e. locks the vault).
pub struct Vault {
    pub(crate) conn: Connection,
    pub(crate) path: PathBuf,
    pub(crate) pass: Passphrase,
    _lock: File,
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn acquire_lock(path: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(sidecar(path, ".lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(TryLockError::WouldBlock) => Err(DbError::AlreadyOpen),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

#[cfg(unix)]
pub(crate) fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}
#[cfg(not(unix))]
pub(crate) fn restrict_permissions(_path: &Path) {}

/// SQLCipher sets up its crypto provider lazily on the first keyed connection. When several
/// threads make their *first* keyed connection at the same moment (for example a test suite,
/// or the app opening a vault while a backup verifies another), that set-up can race and fail
/// with "PRAGMA key requires a key of one or more characters". Doing it once, up front, on a
/// throwaway in-memory connection removes the race; later connections are fully concurrent.
fn init_crypto_once() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        if let Ok(c) = Connection::open_in_memory() {
            let _ = c.pragma_update(None, "key", "ledgerflow crypto warm-up");
            let _ = c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            });
        }
    });
}

/// Opens + keys a connection and applies the safety pragmas.
pub(crate) fn open_connection(path: &Path, pass: &Passphrase, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    init_crypto_once();
    let conn = Connection::open_with_flags(path, flags)?;
    conn.pragma_update(None, "key", pass.as_str())?;
    // Reading the schema forces key verification.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })
    .map_err(|_| DbError::WrongPassphrase)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    let _mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    restrict_permissions(path);
    Ok(conn)
}

fn seed_currencies(conn: &Connection) -> Result<()> {
    let mut stmt =
        conn.prepare("INSERT OR IGNORE INTO currencies (code, exponent) VALUES (?1, ?2)")?;
    for code in Currency::supported() {
        let c = Currency::new(code).map_err(|e| DbError::Other(e.to_string()))?;
        stmt.execute((c.code(), c.exponent()))?;
    }
    Ok(())
}

pub(crate) fn audit(conn: &Connection, event: &str, detail: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO audit_events (at, event, detail) VALUES (?1, ?2, ?3)",
        (now_rfc3339(), event, detail),
    )?;
    Ok(())
}

impl Vault {
    /// Create a brand-new encrypted vault. Refuses to touch an existing file.
    pub fn create(path: &Path, pass: &Passphrase, init: &WorkspaceInit) -> Result<Self> {
        if path.exists() {
            return Err(DbError::AlreadyExists(path.display().to_string()));
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let lock = acquire_lock(path)?;
        let built = (|| -> Result<Connection> {
            let mut conn = open_connection(path, pass, true)?;
            migrate::run(&mut conn, MIGRATIONS, &now_rfc3339())?;
            seed_currencies(&conn)?;
            conn.execute(
                "INSERT INTO workspace (id, uuid, name, reporting_currency, country, date_format,
                    fiscal_year_start_month, budgeting_method, is_demo, created_at)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                (
                    new_uuid(),
                    init.name.trim(),
                    init.reporting_currency.code(),
                    &init.country,
                    &init.date_format,
                    init.fiscal_year_start_month,
                    &init.budgeting_method,
                    i64::from(init.is_demo),
                    now_rfc3339(),
                ),
            )?;
            audit(&conn, "vault_created", "")?;
            Ok(conn)
        })();
        match built {
            Ok(conn) => Ok(Self {
                conn,
                path: path.to_path_buf(),
                pass: pass.clone(),
                _lock: lock,
            }),
            Err(e) => {
                // We created these files moments ago; remove the partial vault.
                for p in [
                    path.to_path_buf(),
                    sidecar(path, "-wal"),
                    sidecar(path, "-shm"),
                ] {
                    let _ = std::fs::remove_file(p);
                }
                Err(e)
            }
        }
    }

    pub fn open(path: &Path, pass: &Passphrase) -> Result<Self> {
        Self::open_with(path, pass, MIGRATIONS)
    }

    pub(crate) fn open_with(
        path: &Path,
        pass: &Passphrase,
        migrations: &[Migration],
    ) -> Result<Self> {
        if !path.exists() {
            return Err(DbError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("vault not found: {}", path.display()),
            )));
        }
        let lock = acquire_lock(path)?;
        let conn = open_connection(path, pass, false)?;
        let mut vault = Self {
            conn,
            path: path.to_path_buf(),
            pass: pass.clone(),
            _lock: lock,
        };
        let current = migrate::current_version(&vault.conn)?;
        let todo = migrate::pending(&vault.conn, migrations)?;
        if todo > 0 {
            if current > 0 {
                // Safety net before any schema change.
                let dest = sidecar(path, &format!(".pre-migration-v{current}.lfbackup"));
                if !dest.exists() {
                    vault.create_backup(&dest)?;
                }
            }
            migrate::run(&mut vault.conn, migrations, &now_rfc3339())?;
            audit(&vault.conn, "schema_migrated", &format!("from v{current}"))?;
        }
        seed_currencies(&vault.conn)?;
        Ok(vault)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Change the encryption passphrase (SQLCipher rekey), then verify the new
    /// key from a second connection before reporting success.
    pub fn change_passphrase(&mut self, new: &Passphrase) -> Result<()> {
        self.conn.pragma_update(None, "rekey", new.as_str())?;
        self.pass = new.clone();
        audit(&self.conn, "passphrase_changed", "")?;
        // Flush WAL so the on-disk file carries the new key, then verify.
        let _ = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        init_crypto_once();
        let check = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        check.pragma_update(None, "key", new.as_str())?;
        check
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(|_| DbError::Other("rekey verification failed".into()))?;
        Ok(())
    }

    /// True when `candidate` equals the passphrase this vault was unlocked with.
    pub fn verify_passphrase(&self, candidate: &Passphrase) -> bool {
        let (a, b) = (self.pass.as_str().as_bytes(), candidate.as_str().as_bytes());
        // constant-time compare: no early exit on first differing byte
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    /// Full integrity verification: structure, foreign keys, and page MACs.
    pub fn integrity_check(&self) -> Result<()> {
        check_integrity(&self.conn)
    }
}

pub(crate) fn check_integrity(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA integrity_check")?;
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    if rows != ["ok"] {
        return Err(DbError::IntegrityCheckFailed(rows.join("; ")));
    }
    let mut stmt = conn.prepare("PRAGMA cipher_integrity_check")?;
    let bad: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    if !bad.is_empty() {
        return Err(DbError::IntegrityCheckFailed(format!(
            "{} corrupt pages",
            bad.len()
        )));
    }
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let fk = stmt.query_map([], |r| r.get::<_, String>(0))?.count();
    if fk > 0 {
        return Err(DbError::IntegrityCheckFailed(format!(
            "{fk} foreign key violations"
        )));
    }
    Ok(())
}

/// Random v4 UUID (OS CSPRNG) for stable external identifiers.
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}
