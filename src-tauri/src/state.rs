use crate::error::CmdError;
use database::Vault;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Process-wide state. The unlocked vault lives only in memory here; dropping it
/// closes the database, releases the instance lock and zeroizes the passphrase.
pub struct AppState {
    vault: Mutex<Option<Vault>>,
    started: Instant,
    last_activity_ms: AtomicU64,
    autolock_minutes: AtomicU64,
    pub data_dir: Mutex<PathBuf>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            vault: Mutex::new(None),
            started: Instant::now(),
            last_activity_ms: AtomicU64::new(0),
            autolock_minutes: AtomicU64::new(15),
            data_dir: Mutex::new(PathBuf::new()),
        }
    }

    pub fn touch(&self) {
        let ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last_activity_ms.store(ms, Ordering::Relaxed);
    }

    pub fn idle_minutes(&self) -> u64 {
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        now.saturating_sub(self.last_activity_ms.load(Ordering::Relaxed)) / 60_000
    }

    pub fn set_autolock_minutes(&self, m: u64) {
        self.autolock_minutes.store(m, Ordering::Relaxed);
    }

    pub fn autolock_minutes(&self) -> u64 {
        self.autolock_minutes.load(Ordering::Relaxed)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.lock().map(|d| d.clone()).unwrap_or_default()
    }

    fn guard(&self) -> Result<std::sync::MutexGuard<'_, Option<Vault>>, CmdError> {
        self.vault
            .lock()
            .map_err(|_| CmdError::new("internal", "internal state error; restart LedgerFlow"))
    }

    pub fn with_vault<T>(
        &self,
        f: impl FnOnce(&mut Vault) -> Result<T, CmdError>,
    ) -> Result<T, CmdError> {
        let mut g = self.guard()?;
        let v = g.as_mut().ok_or_else(CmdError::locked)?;
        self.touch();
        f(v)
    }

    pub fn install(&self, v: Vault) -> Result<(), CmdError> {
        *self.guard()? = Some(v);
        self.touch();
        Ok(())
    }

    /// Returns true if a vault was open.
    pub fn lock(&self) -> bool {
        match self.vault.lock() {
            Ok(mut g) => g.take().is_some(),
            Err(_) => false,
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.vault.lock().map(|g| g.is_some()).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use database::{Passphrase, WorkspaceInit};

    fn vault(dir: &std::path::Path) -> Vault {
        Vault::create(
            &dir.join("s.lfvault"),
            &Passphrase::new("correct horse battery").unwrap(),
            &WorkspaceInit {
                name: "S".into(),
                reporting_currency: finance_core::Currency::new("USD").unwrap(),
                country: String::new(),
                date_format: "YYYY-MM-DD".into(),
                fiscal_year_start_month: 1,
                budgeting_method: "category".into(),
                is_demo: false,
            },
        )
        .unwrap()
    }

    #[test]
    fn commands_fail_closed_when_locked_and_lock_releases_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let s = AppState::new();
        assert_eq!(s.with_vault(|_| Ok(())).unwrap_err().code, "locked");
        s.install(vault(dir.path())).unwrap();
        assert!(s.is_unlocked());
        assert!(s.with_vault(|v| Ok(v.path().exists())).unwrap());
        assert!(s.lock());
        assert!(!s.lock(), "second lock is a no-op");
        assert_eq!(s.with_vault(|_| Ok(())).unwrap_err().code, "locked");
        // The instance lock and DB handle were released: the same file reopens.
        Vault::open(
            &dir.path().join("s.lfvault"),
            &Passphrase::unchecked("correct horse battery"),
        )
        .unwrap();
    }

    #[test]
    fn idle_clock_resets_on_touch() {
        let s = AppState::new();
        s.touch();
        assert_eq!(s.idle_minutes(), 0);
        s.set_autolock_minutes(5);
        assert_eq!(s.autolock_minutes(), 5);
    }
}
