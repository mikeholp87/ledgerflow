# Project status — 2026-12-07 (end of session 1)

**Phase 1 (secure core) is implemented and verified on Debian Linux only. Not production-ready** (see limits). Windows is untested. Nothing has been signed or packaged into installers.

## Completed
Encrypted vault · migrations · backup/restore (verified archives, daily auto-backup + retention) · rekey · auto-lock · accounts (all asset/liability subtypes, multi-currency, opening balances via ledger) · categories/payees/tags with safe merge · income/expense/split/refund/transfer/FX transfer/loan payment/adjustment · edit with revisions · void by reversal · reconciled-posting protection · derived balances · virtualized register with running balances/search/filters/keyboard nav · dashboard (tiles, 3 charts + table alternatives, accounts, recent, per-workspace layout) · manual exchange rates with missing-rate warnings · demo vault · onboarding wizard (create/open/restore/demo, starter profiles, passphrase-loss acknowledgement) · settings (appearance, security, backup, rates, categories/payees, integrity check) · command palette & shortcuts (Ctrl+N/K/F, Ctrl+Shift+S) · light/dark/system, density, font size, reduced motion · CI workflows · setup scripts · docs.

## Tests run (real results, 2026-12-07, Debian forky, this machine)
| Command | Result |
|---|---|
| `cargo fmt --all --check` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo test --workspace` | 48 passed, 0 failed (finance-core 15, database 11, ledger 16 + 1 property × 24 cases, app 5) |
| `pnpm typecheck` / ESLint | pass / pass |
| `pnpm test` (Vitest) | 11 passed |
| `pnpm test:e2e` (Playwright, system Chrome, fake backend) | 8 passed (incl. axe a11y + WCAG AA contrast, both themes) |
| `cargo audit` | 0 vulnerabilities, 1 "unmaintained" warning (chrono, transitive) |
| `cargo deny check …` / `pnpm audit --prod` | pass / clean |
| `pnpm tauri build --debug --no-bundle`, `pnpm smoke` | pass (loads, stays alive) |
| Native app screenshots (onboarding, demo dashboard) | inspected: rendering correct; a dark-mode `<select>` bug found and fixed |
| Windows, other distros, installers (deb/AppImage/rpm/msi/nsis), signing | **not run** |

Acceptance scenarios A, B, D, G, H pass; C, E, F, I are pending later phases (not faked).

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
- **Not implemented from the Phase 1 brief:** bulk categorize/tag/edit, saved searches, column customization, undo/redo (Ctrl+Z/Shift+Z left to text inputs), import (Ctrl+I), walkthrough tour, accent colour/language/timezone settings, revision-history viewer (only the revision number shows), encrypted attachments, desktop notifications, audit-log UI, OS keyring unlock.
- Budgeting method and date format are stored but not yet used (UI shows ISO dates).
- Edit dialog supports expense/income/refund/transfer only; other kinds: void and re-enter.
- Dashboard widgets: reorder/hide/wide-or-half only (no free resize).
- Flow metrics in foreign currency use the period-end rate; no FX gain/loss reporting.
- Memory target missed; first-run walkthrough absent.
- UI e2e uses a fake backend; no automated test drives the real Tauri window.
- `postings.entry_date` denormalisation relies on triggers (tested via suite); bulk load slows with triggers.

## Security concerns
Unaudited; no lockout/backoff on passphrase attempts; an XSS in the webview could call allowed commands while unlocked; vault files only chmod 0600 (no Windows ACLs); transitive `chrono` unmaintained; demo vault uses a known passphrase by design.

## Remaining tasks / next steps
1. Phase 2: budgets, recurring + calendar, goals, reconciliation (scenario C, I), reports.
2. Close Phase 1 gaps above (undo/redo, bulk edit, saved searches, tour, revision viewer).
3. Windows build + smoke + packaging; install/uninstall tests; rpm/AppImage on a clean VM.
4. Real-Tauri e2e (tauri-driver) and a 100k-row UI scroll test.
5. Reduce idle memory (measure with a vault open; lazy panels).
6. Phase 3 importers with hardening and scenario E/F.
