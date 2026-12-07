# Changelog

## 0.1.0 — unreleased (Phase 1: secure core)
- Encrypted SQLCipher vault with versioned migrations, rekey, single-instance lock, verified backup/restore archives
- Double-entry ledger: accounts, categories, payees, tags; income, expense, split, refund, transfer, FX transfer, loan payment, adjustment; edit with revisions; void by reversal
- Derived balances, paged register with running balances, dashboard metrics, manual exchange rates with explicit missing-rate reporting
- Tauri v2 shell with typed IPC, auto-lock, daily auto-backup with retention
- React UI: onboarding wizard, dashboard, accounts, transactions, settings, command palette, themes
- Synthetic demo vault; 1k–1M entry benchmark harness
