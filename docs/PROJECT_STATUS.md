# Project status — 2026-12-07 (end of session 3: Phase 3)

**Phases 1, 2 and 3 are implemented and verified on Debian Linux only. Not production-ready** (see limits). Windows is untested. Nothing has been signed or packaged into installers.

## Completed (Phase 3, this session)
Statement import: CSV (delimiter/encoding detection, suggested column mapping, signed / debit-credit / directed amount layouts, decimal-comma formats, saved mappings), OFX/QFX (SGML and XML, multiple statements per file, ORIGCURRENCY noted), QIF (bank/cash/credit-card, splits, `[Account]` transfers) · stage → review → confirm → history flow; nothing reaches the ledger until confirmed · **de-duplication**: exact institution-id matching backed by a partial unique index, fingerprint matching with multiplicity for id-less files, fuzzy match to existing entries (amount ± 3 days, default = link and mark cleared, never drop), conflicts surfaced · **transfer matching** (convert the other half of a transfer that was imported as uncategorised, or let a rule mark a transfer) · **import rollback** (voids by reversal, restores linked/converted entries, refuses if reconciled, edited since, or relied on by a later import; always audited) · **rules engine** (payee/memo contains/equals/starts/ends/regex, amount, direction, account → category, payee, tags, classification, transfer; first match wins per field; linear-time regex) · **XLSX report export** · multi-currency handling (statement currency must match the account; mixed-currency CSV lines are held, not converted) · schema v3 with tested v1→v3 upgrade · 20 new IPC commands with a round-trip test · Import and Rules pages.

## Completed (Phase 2)
Budget Planner (category, zero-based, envelope, percentage, 50/30/20, custom; monthly/annual/custom periods; scope; rollover none/unused/all; copy previous period; suggestions from history; move money between categories; prior-year comparison; status + forecast) · Bills and Income (schedules, idempotent drafts, upcoming/overdue/snooze/skip, record payment, optional auto-post, calendar, subscriptions with price changes and duplicate hints, recurring detection) · Savings Goals (earmarks that can't double count, progress/required/estimate/shortfall, what-if projections, history) · Reconciliation (exact-zero completion, documented visible adjustment, audited reopen, history, stale-account alert) · Reports (8 reports with filters, drill-down, metadata, saved configs, CSV + HTML export, print layout) · dashboard widgets for bills, budget and goals · schema v2 with tested v1→v2 upgrade · IPC round-trip tests.

## Completed (Phase 1)
Encrypted vault · migrations · backup/restore (verified archives, daily auto-backup + retention) · rekey · auto-lock · accounts (all asset/liability subtypes, multi-currency, opening balances via ledger) · categories/payees/tags with safe merge · income/expense/split/refund/transfer/FX transfer/loan payment/adjustment · edit with revisions · void by reversal · reconciled-posting protection · derived balances · virtualized register with running balances/search/filters/keyboard nav · dashboard (tiles, 3 charts + table alternatives, accounts, recent, per-workspace layout) · manual exchange rates with missing-rate warnings · demo vault · onboarding wizard (create/open/restore/demo, starter profiles, passphrase-loss acknowledgement) · settings (appearance, security, backup, rates, categories/payees, integrity check) · command palette & shortcuts (Ctrl+N/K/F, Ctrl+Shift+S) · light/dark/system, density, font size, reduced motion · CI workflows · setup scripts · docs.

## Tests run (real results, 2026-12-07, Debian forky, this machine)
| Command | Result |
|---|---|
| `cargo fmt --all --check` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo test --workspace` | **132 passed, 0 failed** (finance-core 15, database 12, importers 19, ledger dateutil 2, acceptance 17, properties 1, budgets 10, recurring 10, goals/reconciliation 10, imports 19, reports 9, app crate 8 incl. 3 end-to-end IPC tests) |
| `pnpm typecheck` / ESLint | pass / pass |
| `pnpm test` (Vitest) | 16 passed |
| `pnpm test:e2e` (Playwright, system Chrome, fake backend) | 19 passed (axe accessibility + WCAG AA contrast on every page incl. Import and Rules, both themes; Phase 2 and 3 flows) |
| `cargo audit` | 0 vulnerabilities, 1 "unmaintained" warning (chrono, transitive) |
| `cargo deny check …` / `pnpm audit --prod` | pass / clean |
| `pnpm tauri build --no-bundle` (release), `scripts/smoke.sh target/release/ledgerflow` | pass: loads and stays alive; page load 1.34 s on this run (Phase 1 runs: 1.23–1.29 s); binary 31.7 MiB |
| Native app screenshots (onboarding, demo dashboard) | inspected: rendering correct; a dark-mode `<select>` bug found and fixed |
| Windows, other distros, installers (deb/AppImage/rpm/msi/nsis), signing | **not run** |

Acceptance scenarios **A–I all pass** (E and F in `crates/ledger/tests/imports.rs` and again through the real IPC layer).

**Import performance** (release build, 20,000-line OFX onto an account already holding 20,000 manual entries; `cargo run --release -p ledger --example import_bench -- 20000`): parse 40 ms · stage 4.3–5.0 s (≈ 0.2 ms/line: de-dup + fuzzy + transfer lookups) · review page of 200 rows 1 ms · commit 5.2–7.5 s · re-stage of the same file 0.6–0.8 s (all 20,000 recognised as duplicates) · roll back 8–9.5 s. An amount index was tried for transfer matching and removed: it gave no measurable gain.

## Measured performance (Intel Core 7 150U, 31 GB RAM, NVMe, Debian forky; release build of `ledger` bench)
| Entries | register page (100 rows) | keyset page 2 | search | dashboard month flow | net worth | 12-month series |
|---|---|---|---|---|---|---|
| 1,000 | 2.7 ms | 2.6 ms | 1.6 ms | 0.03 ms | 0.4 ms | 0.4 ms |
| 10,000 | 3.4 ms | 3.1 ms | 9.3 ms | 0.07 ms | 3.7 ms | 3.9 ms |
| 100,000 | 27 ms | 20 ms | 87 ms | 0.12 ms | 48 ms | 48 ms |
| 1,000,000 | 175 ms | 162 ms | 469 ms | 0.16 ms | 517 ms | 488 ms |
(1M run measured earlier in the session, with the same query code; all-time `period_flow` at 1M: 0.79 s. Bulk load 1M: 156 s via per-row triggers; 100k: 4.8 s.)
App (release build, onboarding screen idle): page load **≈1.25 s** (3 runs: 1234–1289 ms), binary 22.7 MiB, memory **265 MiB PSS total** (ledgerflow 127, WebKit web 111, WebKit network 28; ~154 MiB private) — **above the 200 MB target**, dominated by WebKitGTK. Idle CPU ≈ 0–3 %. Not measured: Windows, 100k-entry UI scrolling, memory with a large vault open.

## Known bugs / gaps
- **Phase 2 gaps:** envelope/percentage/50-30-20 views exist but there is no UI to choose bucket targets other than 50/30/20; no multi-month budget table; goals support one currency per goal with manual earmarks (no automatic contributions); recurring detection only suggests expenses; no notifications for due bills (in-app only); reports have XLSX but no PDF (use Print in the report view); no report charts for all kinds (cash flow and spending only); drill-down capped at 2,000 rows; reconciliation is not yet wired to imported statements (the statement balance is shown at import review only) and no "clear while editing" shortcuts; budgets are in the workspace reporting currency only.
- **Not verified in the real window:** Phase 2 pages were exercised with Playwright (fake backend) and their Rust side with integration + IPC round-trip tests, but I could not click through the native Wayland window; only startup and the Phase 1 screens were seen natively.
- **Not implemented from the Phase 1 brief:** bulk categorize/tag/edit, saved searches, column customization, undo/redo (Ctrl+Z/Shift+Z left to text inputs), import (Ctrl+I), walkthrough tour, accent colour/language/timezone settings, revision-history viewer (only the revision number shows), encrypted attachments, desktop notifications, audit-log UI, OS keyring unlock.
- Budgeting method and date format are stored but not yet used (UI shows ISO dates).
- Edit dialog supports expense/income/refund/transfer only; other kinds: void and re-enter.
- Dashboard widgets: reorder/hide/wide-or-half only (no free resize).
- Flow metrics in foreign currency use the period-end rate; no FX gain/loss reporting.
- Memory target missed; first-run walkthrough absent.
- UI e2e uses a fake backend; no automated test drives the real Tauri window.
- `postings.entry_date` denormalisation relies on triggers (tested via suite); bulk load slows with triggers.

- **Phase 3 gaps:** only synthetic statements were tested (no real bank exports; real files vary, so expect to adjust CSV mappings); no investment OFX/QIF, no Quicken `.qdf`; rules are applied only while staging an import (not to existing transactions) and can't yet be dragged to reorder (edit the order number); the review screen edits category/transfer and the action, not payee, memo or split amounts; match window is fixed at ±3 days; matching/transfer candidates only consider uncategorised counterparts; QIF has no transaction ids (de-dup relies on fingerprints); OFX/CSV dates ignore time zones; parsers were unit-tested with hostile samples but not fuzzed; XLSX output was checked as a valid container, not opened in Excel/LibreOffice here; PDF export absent; import of a 100k-line file would take ≈ 20–25 s to stage (not measured at that size).
- **Not verified in the real window (Phase 3):** Import and Rules pages were exercised with Playwright against a fake backend; the Rust side with integration and IPC round-trip tests. The release build launches (smoke test passes) but I did not click through the native window.

## Security concerns
Import surface: files are read only from a path chosen in a Rust-side dialog and re-validated (absolute, known extension, regular file, ≤ 25 MiB, ≤ 100,000 rows); OFX is read by a tag tokenizer with no DTD/entity expansion; CSV text cells are never executed (XLSX writes strings, CSV export neutralises formulas); regexes are linear-time and size-limited. Not fuzzed. Unaudited; no lockout/backoff on passphrase attempts; an XSS in the webview could call allowed commands while unlocked; vault files only chmod 0600 (no Windows ACLs); transitive `chrono` unmaintained; demo vault uses a known passphrase by design.

## Remaining tasks / next steps
1. Try real bank exports (OFX/CSV from your own banks) and fix mapping/parsing surprises; add anonymised fixtures.
2. Phase 3 follow-ups: apply rules to existing transactions, rule reordering UI, editing payee/memo/splits during review, PDF export, reconcile directly from an imported statement, fuzz the parsers.
3. Close Phase 1/2 gaps above (undo/redo, bulk edit, saved searches, tour, revision viewer, due-bill notifications).
4. Phase 4 (debt planner, forecast, net-worth history, investments, retirement).
5. Windows build + smoke + packaging; install/uninstall tests; rpm/AppImage on a clean VM.
6. Real-Tauri e2e (tauri-driver) and a 100k-row UI scroll test; reduce idle memory.
