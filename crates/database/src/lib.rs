//! Encrypted SQLCipher vault: open/create/rekey, migrations, backup/restore.

mod backup;
mod error;
pub mod migrate;
mod vault;

pub use backup::{
    backup_file_name, preview_backup, prune_backups, restore_backup, BackupInfo, BackupPreview,
    Manifest,
};
pub use error::{DbError, Result};
pub use vault::{new_uuid, now_rfc3339, Passphrase, Vault, WorkspaceInit, MIN_PASSPHRASE_LEN};

#[cfg(test)]
mod tests;
