# Changelog

## 0.2.0 — unreleased (Phase 2: practical budgeting)
- Schema v2 (`0002_planning`): budgets, recurring schedules, goals, reconciliations, saved reports; tested v1→v2 upgrade with pre-migration backup
- Budget Planner: six methods, rollovers, envelope no-new-money guard, suggestions, templates, prior-year comparison
- Bills and Income: idempotent draft occurrences, calendar, snooze/skip, optional auto-post, subscriptions with price changes, recurring detection
- Savings goals with earmarks and what-if projections; reconciliation with audited reopen; eight reports with drill-down, saved configs, CSV/HTML export
- Dashboard widgets for bills, budget status and goals; end-to-end IPC tests

## 0.1.0 — unreleased (Phase 1: secure core)
- Encrypted SQLCipher vault with versioned migrations, rekey, single-instance lock, verified backup/restore archives
- Double-entry ledger: accounts, categories, payees, tags; income, expense, split, refund, transfer, FX transfer, loan payment, adjustment; edit with revisions; void by reversal
- Derived balances, paged register with running balances, dashboard metrics, manual exchange rates with explicit missing-rate reporting
- Tauri v2 shell with typed IPC, auto-lock, daily auto-backup with retention
- React UI: onboarding wizard, dashboard, accounts, transactions, settings, command palette, themes
- Synthetic demo vault; 1k–1M entry benchmark harness
