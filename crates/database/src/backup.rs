use crate::error::{DbError, Result};
use crate::migrate::{self, MIGRATIONS};
use crate::vault::{
    check_integrity, now_rfc3339, open_connection, restrict_permissions, Passphrase, Vault,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const FORMAT_VERSION: u32 = 1;
const DB_NAME: &str = "vault.db";
const MANIFEST_NAME: &str = "manifest.json";
/// Refuse absurd archives (zip bombs): 64 GiB database cap, 1 MiB manifest cap.
const MAX_DB_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Contains no financial data: only what is needed to validate the archive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub format_version: u32,
    pub schema_version: i64,
    pub created_at: String,
    pub db_sha256: String,
    pub db_size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub manifest: Manifest,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupPreview {
    pub manifest: Manifest,
    pub workspace_name: String,
    pub account_count: i64,
    pub entry_count: i64,
}

fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or_default());
        total += n as u64;
    }
    Ok((
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        total,
    ))
}

fn read_manifest<R: Read + std::io::Seek>(zip: &mut ZipArchive<R>) -> Result<Manifest> {
    let entry = zip
        .by_name(MANIFEST_NAME)
        .map_err(|_| DbError::BackupInvalid("missing manifest".into()))?;
    let mut buf = String::new();
    entry.take(MAX_MANIFEST_BYTES).read_to_string(&mut buf)?;
    let m: Manifest = serde_json::from_str(&buf)
        .map_err(|e| DbError::BackupInvalid(format!("bad manifest: {e}")))?;
    if m.format_version > FORMAT_VERSION {
        return Err(DbError::BackupInvalid(format!(
            "backup format v{} is newer than supported v{FORMAT_VERSION}",
            m.format_version
        )));
    }
    Ok(m)
}

/// Extracts and verifies the database from an archive into `dir`; returns its path.
fn extract_verified(archive: &Path, dir: &Path) -> Result<(PathBuf, Manifest)> {
    let mut zip = ZipArchive::new(File::open(archive)?)
        .map_err(|e| DbError::BackupInvalid(format!("not a valid archive: {e}")))?;
    let manifest = read_manifest(&mut zip)?;
    if manifest.db_size > MAX_DB_BYTES {
        return Err(DbError::BackupInvalid("database too large".into()));
    }
    let out = dir.join(DB_NAME); // fixed name: archive entry names never become paths
    {
        let entry = zip
            .by_name(DB_NAME)
            .map_err(|_| DbError::BackupInvalid("missing database".into()))?;
        let mut f = File::create(&out)?;
        let copied = std::io::copy(&mut entry.take(manifest.db_size + 1), &mut f)?;
        f.flush()?;
        f.sync_all()?;
        if copied != manifest.db_size {
            return Err(DbError::BackupInvalid(
                "size does not match manifest".into(),
            ));
        }
    }
    let (sha, _) = sha256_file(&out)?;
    if sha != manifest.db_sha256 {
        return Err(DbError::BackupInvalid(
            "checksum mismatch (archive is damaged)".into(),
        ));
    }
    restrict_permissions(&out);
    Ok((out, manifest))
}

impl Vault {
    /// Consistent online snapshot (VACUUM INTO keeps SQLCipher encryption with
    /// the same key), verified, wrapped into a single portable archive, and
    /// re-read to confirm the result before reporting success.
    pub fn create_backup(&self, dest: &Path) -> Result<BackupInfo> {
        if dest.exists() {
            return Err(DbError::AlreadyExists(dest.display().to_string()));
        }
        let dir = dest
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let tmp = tempfile::tempdir_in(dir)?;
        let snap = tmp.path().join(DB_NAME);
        let snap_str = snap
            .to_str()
            .ok_or_else(|| DbError::Other("non-UTF-8 backup path".into()))?;
        self.conn.execute("VACUUM INTO ?1", [snap_str])?;

        // Verify the snapshot is readable with our key and structurally sound.
        let schema_version = {
            let check = open_connection(&snap, &self.pass, false)?;
            check_integrity(&check)?;
            migrate::current_version(&check)?
        };
        // Remove WAL sidecars produced by the verification open.
        let (sha, size) = {
            for suffix in ["-wal", "-shm"] {
                let mut p = snap.as_os_str().to_owned();
                p.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(p));
            }
            sha256_file(&snap)?
        };
        let manifest = Manifest {
            format_version: FORMAT_VERSION,
            schema_version,
            created_at: now_rfc3339(),
            db_sha256: sha,
            db_size: size,
        };

        let partial = tmp.path().join("archive.partial");
        {
            let mut zw = ZipWriter::new(File::create(&partial)?);
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(true);
            zw.start_file(MANIFEST_NAME, opts)?;
            zw.write_all(
                serde_json::to_string_pretty(&manifest)
                    .map_err(|e| DbError::Other(e.to_string()))?
                    .as_bytes(),
            )?;
            zw.start_file(DB_NAME, opts)?;
            std::io::copy(&mut File::open(&snap)?, &mut zw)?;
            zw.finish()?.sync_all()?;
        }
        // Verify-after-write: re-extract and re-hash before publishing.
        let verify_dir = tempfile::tempdir_in(dir)?;
        extract_verified(&partial, verify_dir.path())?;
        std::fs::rename(&partial, dest)?;
        restrict_permissions(dest);
        Ok(BackupInfo {
            path: dest.to_path_buf(),
            manifest,
        })
    }
}

/// Inspect a backup without touching any vault. Needs the passphrase to read contents.
pub fn preview_backup(archive: &Path, pass: &Passphrase) -> Result<BackupPreview> {
    let tmp = tempfile::tempdir()?;
    let (db, manifest) = extract_verified(archive, tmp.path())?;
    let conn = open_connection(&db, pass, false)?;
    check_integrity(&conn)?;
    if manifest.schema_version > migrate::latest_version(MIGRATIONS) {
        return Err(DbError::NewerSchema {
            db: manifest.schema_version,
            app: migrate::latest_version(MIGRATIONS),
        });
    }
    let workspace_name: String = conn
        .query_row("SELECT name FROM workspace WHERE id = 1", [], |r| r.get(0))
        .map_err(|_| DbError::BackupInvalid("no workspace in backup".into()))?;
    let account_count = conn.query_row(
        "SELECT count(*) FROM accounts WHERE kind IN ('asset','liability')",
        [],
        |r| r.get(0),
    )?;
    let entry_count = conn.query_row("SELECT count(*) FROM journal_entries", [], |r| r.get(0))?;
    Ok(BackupPreview {
        manifest,
        workspace_name,
        account_count,
        entry_count,
    })
}

/// Restore into `dest`. Everything is validated in a temp dir first. If `dest`
/// exists it is only replaced when `replace_existing` is set, and then it is
/// renamed aside (never deleted).
pub fn restore_backup(
    archive: &Path,
    pass: &Passphrase,
    dest: &Path,
    replace_existing: bool,
) -> Result<()> {
    if dest.exists() && !replace_existing {
        return Err(DbError::DestinationExists(dest.display().to_string()));
    }
    let dir = dest
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = tempfile::tempdir_in(dir)?;
    let (db, _manifest) = extract_verified(archive, tmp.path())?;
    {
        let mut conn = open_connection(&db, pass, false)?;
        check_integrity(&conn)?;
        migrate::run(&mut conn, MIGRATIONS, &now_rfc3339())?; // errors on newer schema
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
    for suffix in ["-wal", "-shm"] {
        let mut p = db.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
    if dest.exists() {
        let mut aside = dest.as_os_str().to_owned();
        aside.push(format!(".pre-restore-{}", now_rfc3339().replace(':', "-")));
        std::fs::rename(dest, PathBuf::from(aside))?;
        for suffix in ["-wal", "-shm"] {
            let mut p = dest.as_os_str().to_owned();
            p.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(p));
        }
    }
    std::fs::rename(&db, dest)?;
    Ok(())
}

/// File name for an automatic backup: `ledgerflow-YYYY-MM-DD-HHMMSS.lfbackup` (UTC).
pub fn backup_file_name() -> String {
    let t = now_rfc3339(); // 2026-12-06T22:10:14.012345Z
    let compact: String = t
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '-' || *c == 'T')
        .collect();
    let (date, time) = compact.split_once('T').unwrap_or((&compact, "000000"));
    format!(
        "ledgerflow-{date}-{}.lfbackup",
        time.get(..6).unwrap_or("000000")
    )
}

/// Keep the newest `keep` automatic backups in `dir`; delete older ones.
/// Only touches files named `ledgerflow-*.lfbackup`. Returns how many were removed.
pub fn prune_backups(dir: &Path, keep: usize) -> Result<usize> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("ledgerflow-") && n.ends_with(".lfbackup"))
        })
        .collect();
    names.sort(); // timestamped names sort chronologically
    let excess = names.len().saturating_sub(keep.max(1));
    for p in names.iter().take(excess) {
        std::fs::remove_file(p)?;
    }
    Ok(excess)
}
