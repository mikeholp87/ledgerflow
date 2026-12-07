use serde::Serialize;

/// Error returned to the webview. `code` is stable and machine-readable;
/// `message` is safe to show to the user (never contains secrets).
#[derive(Debug, Serialize)]
pub struct CmdError {
    pub code: &'static str,
    pub message: String,
}

impl CmdError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn locked() -> Self {
        Self::new("locked", "The vault is locked. Unlock it to continue.")
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("validation", message)
    }
}

impl From<ledger::LedgerError> for CmdError {
    fn from(e: ledger::LedgerError) -> Self {
        use ledger::LedgerError as L;
        let code = match &e {
            L::Validation(_) | L::Money(_) => "validation",
            L::Unbalanced { .. } => "unbalanced",
            L::Protected(_) => "protected",
            L::NotFound(_) => "not_found",
            L::Db(_) | L::Vault(_) => "database",
        };
        Self::new(code, e.to_string())
    }
}

impl From<database::DbError> for CmdError {
    fn from(e: database::DbError) -> Self {
        use database::DbError as D;
        let code = match &e {
            D::WrongPassphrase => "wrong_passphrase",
            D::WeakPassphrase(_) => "weak_passphrase",
            D::AlreadyOpen => "already_open",
            D::AlreadyExists(_) | D::DestinationExists(_) => "exists",
            D::BackupInvalid(_) => "backup_invalid",
            D::NewerSchema { .. } => "newer_schema",
            _ => "database",
        };
        Self::new(code, e.to_string())
    }
}

impl From<finance_core::MoneyError> for CmdError {
    fn from(e: finance_core::MoneyError) -> Self {
        Self::new("validation", e.to_string())
    }
}

impl From<importers::ImportError> for CmdError {
    fn from(e: importers::ImportError) -> Self {
        Self::new("validation", e.to_string())
    }
}

impl From<std::io::Error> for CmdError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e.to_string())
    }
}
