# Security design

| Area | Implementation |
|---|---|
| Encryption at rest | SQLCipher (vendored, built with vendored OpenSSL via rusqlite `bundled-sqlcipher-vendored-openssl`). Verified: file header is not plaintext; wrong passphrase → `WrongPassphrase` without modifying the file; rekey verified from a second connection. |
| Passphrase | ≥12 chars enforced on create/change; held in `Zeroizing<String>`; no `Debug`/log output; compared in constant time for change-passphrase. No recovery mechanism exists by design (stated in onboarding). |
| Locking | Manual lock, backend inactivity timer (default 15 min, `0` = never, stored per vault), dropping the vault closes the DB, releases the file lock and zeroizes the passphrase. |
| IPC | Typed commands only; no SQL, shell or fs exposure. Capability = `core:default`. Settings keys whitelisted. Paths must be absolute with `.lfvault`/`.lfbackup`. CSP: `default-src 'self'`, no remote scripts/connect, `object-src 'none'`. |
| Backups | `VACUUM INTO` snapshot (encrypted with the same key) → integrity check → zip (stored) with SHA-256 manifest → re-extract and re-hash before publishing → atomic rename. Never overwrites a backup. Restore extracts to a temp dir, verifies hash, key, integrity, schema, then moves into a **new** path; `replace_existing` renames the old vault aside (never deletes). Archive entry names never become paths; size capped. |
| Files | Vault/backup files chmod 0600 on Unix. Windows ACL hardening not yet done. |
| Network | None. No telemetry, update checks or background traffic exist in this build. |
| Supply chain | `cargo audit` (no vulnerabilities; chrono "unmaintained" warning transitively via Tauri), `cargo deny` (licences/bans/sources), `pnpm audit` clean as of 2026-12-07. Lockfiles committed. |

## Phase 2 notes
- Report export: the save dialog is opened from Rust, so the webview never supplies a path. CSV text cells starting with `= + - @` tab or CR are prefixed with `'` (numbers untouched); HTML export escapes all text, contains no script and carries a restrictive CSP.
- Recurring items never move money; auto-post only records a ledger transaction the user approved per schedule.
- Reconciliation reopen and budget transfers write audit events (no secrets or amounts beyond what is needed).

## Not implemented yet (do not assume)
OS keyring auto-unlock · encrypted attachments · audit log UI · import fuzzing (importers have size/row caps, no entity expansion, string-only XLSX cells and formula-neutral CSV, but are not fuzzed) · code signing · signed auto-update · Windows file ACLs · secret redaction beyond "never log secrets" · independent review.
