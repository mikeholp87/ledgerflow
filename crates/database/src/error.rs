use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("wrong passphrase, or the file is not a LedgerFlow vault")]
    WrongPassphrase,
    #[error("passphrase must be at least {0} characters")]
    WeakPassphrase(usize),
    #[error("a file already exists at {0}")]
    AlreadyExists(String),
    #[error("this vault is already open in another LedgerFlow window or process")]
    AlreadyOpen,
    #[error("vault schema v{db} is newer than this app supports (v{app}); update LedgerFlow")]
    NewerSchema { db: i64, app: i64 },
    #[error("migration v{0} was modified after being applied; refusing to continue")]
    ChecksumMismatch(i64),
    #[error("integrity check failed: {0}")]
    IntegrityCheckFailed(String),
    #[error("invalid backup: {0}")]
    BackupInvalid(String),
    #[error("restore destination already exists: {0}")]
    DestinationExists(String),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, DbError>;
