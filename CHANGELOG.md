# Changelog

## 0.5.0 — unreleased (Phase 5: business)
- Business profile, clients, tax rates; invoices with draft → issue → payments → void, exact per-rate tax, per-currency receivable and sales-tax accounts, printable escaped HTML copy
- Business reports: profit and loss, who owes you (aging), sales tax, tax labels and summary, overview; accountant workbook (XLSX) and general-ledger CSV
- Schema v8–v9; 30 IPC commands; four new pages
- Fix: the reversal made when voiding an entry now keeps the original's business/personal classification

## 0.4.0 — unreleased (Phase 4: advanced planning)
- Loans: exact amortization, extra-payment what-if, next-payment split estimate, calculator; debt payoff planner (avalanche / snowball / minimum-only comparison)
- Asset valuations (visible adjustments against a Valuation Adjustments equity account) and month-end net-worth history with breakdown
- Cash-flow forecast with shortfall warnings, assumptions list and one-off items
- Investments: securities, prices, FIFO lots, cost basis, realised/unrealised gains, mark-to-market
- Retirement scenarios: projection, exact spending and saving solvers, sensitivity, saved plans
- Schema v4–v7; 25 IPC commands; five new pages
- Fix: intermittent vault-creation failure from a SQLCipher first-use race

## 0.3.0 — unreleased (Phase 3: imports and automation)
- New `importers` crate: CSV (mapping, suggestions, saved profiles), OFX/QFX (SGML + XML), QIF; exact amounts, no silent rounding
- Schema v3 (`0003_imports`): import batches/rows/links with a partial unique index on (account, institution id), profiles, rules; tested v1→v3 upgrade
- Import flow: stage → review → confirm; duplicate detection (id, fingerprint with multiplicity, fuzzy), transfer matching, conflict reporting, multi-currency guard, all-or-nothing commit, audited rollback
- Rules engine (payee/memo/amount/direction/account → category, payee, tags, classification, transfer) with linear-time regex
- XLSX report export; Import and Rules pages; 20 IPC commands with round-trip tests
- Acceptance scenarios E and F pass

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
