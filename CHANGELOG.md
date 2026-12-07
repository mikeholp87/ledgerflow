# Changelog

## 0.5.1 — unreleased (audit)
- Fix: the register can no longer edit or void entries owned by an invoice, payment, trade or valuation (it desynced them from their own records); the error says where to make the change instead
- Fix: voiding an imported entry now frees its statement line, so it can be imported again (it used to be reported as a duplicate forever)
- Fix: the invoice list was silently cut at 1,000 rows, which would have understated aging, sales tax and the overview; no limit now
- Fix: an invoice payment can no longer be paid into an investment holding account
- Fix: import rollback was ~10x slower than needed (unindexed update): 76 s -> 7.9 s for 19,445 entries
- Fix: the trade preview used floating point; it is now exact BigInt maths with half-even rounding and the currency's real exponent
- Fix: three `window.confirm` prompts (delete draft, delete rule, remove loan terms) are now in-app dialogs that can be tested and read by screen readers
- Fix: danger-button and dimmed-row text failed WCAG contrast in dark mode; new foreground token, muted text instead of opacity
- Fix: any successful change now marks every cached page stale, so no report shows pre-change numbers
- Release builds now check integer overflow (no measurable cost); `serde_json` updated to 1.0.157 (two advisories)
- Imported file size is re-checked after reading
- Tests: parser fuzzing (6), audit regressions (6), exact-decimal helper, query cache, confirm flows, exact preview, accessibility sweep of every destructive confirmation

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
