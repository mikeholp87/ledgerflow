# Handoff (session 5 → next)

Read `CLAUDE.md`, then `docs/PROJECT_STATUS.md`. Everything below is verified unless marked.

## Where things are
- Rust: `crates/finance-core`, `crates/database` (migrations `0001_core.sql`, `0002_planning.sql`, `0003_imports.sql`, `0004_loans.sql`, `0005_valuations.sql`, `0006_investments.sql`, `0007_retirement.sql`, `0008_business.sql`, `0009_tax_labels.sql`), **`crates/importers`** (pure CSV/OFX/QFX/QIF parsers: bytes in, `ParsedStatement` out; no DB, no I/O), `crates/ledger` (`tx.rs` builders, `journal.rs` write path, `balances.rs`, `register.rs`, `budget.rs`, `recurring.rs`, `goals.rs`, `reconcile.rs`, `reports.rs`, `dateutil.rs`, `import.rs`, `rules.rs`, `xlsx.rs`, **`loans.rs` (amortization + debt planner), `valuation.rs` (valuations + net-worth history), `forecast.rs`, `investments.rs` (lots/positions), `retirement.rs`, **`business.rs` (profile/clients/tax rates), `invoicing.rs` (draft→issue→pay→void + printable HTML), `business_reports.rs` (P&L, aging, sales tax, tax labels, overview, fiscal year), `accountant.rs` (workbook + ledger CSV)**, `demo.rs`, `examples/bench.rs`, `examples/import_bench.rs`), `src-tauri/src/{commands,state,error,main,ipc_tests}.rs`.
- Frontend: `src/features/{onboarding,dashboard,accounts,transactions,budget,bills,goals,reconcile,reports,imports,rules,debt,networth,forecast,investments,retirement,business,settings,roadmap}`, `src/components` (Shell, Chart lazy ECharts, CommandPalette, ui/), `src/lib/{ipc,money,dates,types}.ts`, `src/stores`.
- Tests: `crates/*/src/tests.rs`, `crates/ledger/tests/`, `src/**/*.test.ts(x)`, `e2e/`. CI: `.github/workflows/`.

## How to add a feature (pattern)
1. Pure/domain logic + SQL in `crates/ledger` with tests (acceptance + property where money moves).
2. New table/column → **new** numbered migration (next is `0004`); never edit `0001`–`0009` once released (0003 was edited during Phase 3 development before any push). Add a v(n-1)→v(n) upgrade test like `v1_vault_upgrades_to_current_schema…`.
3. Typed command in `src-tauri/src/commands.rs`, register in `main.rs`; mirror the type in `src/lib/types.ts` and wrapper in `ipc.ts` (JS arg names are camelCase of Rust param names).
4. UI + Vitest/e2e; update docs and `PROJECT_STATUS.md`.

## Gotchas
- `src-tauri/src/ipc_tests.rs` drives the REAL command layer through Tauri's mock runtime using the same camelCase arg names as `src/lib/ipc.ts`; add a call there for every new command (it caught nothing wrong this time, but a typo in an arg name would otherwise only fail at runtime). It needs `tauri://localhost` as the origin and `generate_context!()` (so `dist/` must exist).
- The IPC handler list lives in the `handler!()` macro in `main.rs` (shared by the app and the tests); `choose_file`/`report_export` are generic over `Runtime` for that reason.
- Dates sent to the backend (`today`) come from the UI's local clock; demo seeding uses UTC. The backend never reads the clock for business logic (except audit timestamps).
- Money in TS: use `parseAmount`/`minorToDecimal` (BigInt); `Number()` only for chart values. Don't build money with `Number(...)/100`.
- `cargo` and `npx` output is rewritten by an `rtk` hook here; `rtk proxy cargo …` gives raw output. `pnpm lint` also hits it; run `node node_modules/eslint/bin/eslint.js .`.
- `pnpm build` must have produced `dist/` before plain `cargo clippy/test -p ledgerflow` (Tauri's `generate_context!`).
- Tauri commands must stay `async` (sync ones run on the main thread).
- WebKitGTK is Wayland-native: `xdotool` can't see/click the window; screenshots via `spectacle -b -n -f -o file.png`.
- SQLCipher logs `ERROR CORE hmac check failed` on wrong-key tests — expected.
- pnpm 12 reports `@tanstack/react-table skills` awaiting build-script approval; not needed.

- **Imports:** a `ParsedStatement` is staged into `import_rows` (no ledger effect), reviewed, then `import::commit` posts everything in ONE transaction through `post_entry_tx`/`replace_entry_tx`. `import_links` ties statement lines to entries; its partial unique index (account, external id) is the last line of defence against double posting, and rollback deactivates links so a corrected file can be re-imported. Matched/converted existing entries keep undo data in `import_rows.undo_json`. Rollback is refused if a *later* batch links the same entries.
- Statement files are only read from a path chosen in the Rust file dialog (`choose_file` → `open_statement`) and re-validated in `read_statement`.
- The repo folder was renamed `moneydesk` → `ledgerflow` to match GitHub; old `/home/mikeh/Projects/moneydesk` paths in old logs/memory are stale.

- **Phase 4 model:** planning modules (`loans`, `forecast`, `retirement`) are pure projections that never write the ledger. `valuation::record` and `investments::{buy,sell}` do write, always as ordinary balanced entries: valuations post against the "Valuation Adjustments" equity account (created lazily by `valuation::valuation_account`, since `init_chart` is idempotent and skips vaults that already have a chart); each holding is its own asset account (`holdings` table). Gains therefore reach net worth through equity, never income. Trades and valuations must be date-ordered per holding/account because each is measured against the balance at its date.
- Quantities are exact decimals validated as plain numbers (no exponents); money is minor units; every rounding is half-even and explicit. Solvers (`max_sustainable_spending`, `additional_contribution_needed`) are binary searches over the same projection function and are tested to be exact at the boundary (success at N, failure at N+1).
- **Flaky-test lesson:** a failure inside the shared test `setup()` was an intermittent SQLCipher first-use race, not a test problem (see `database::vault::init_crypto_once`). When a suite fails once and passes on rerun, loop it before dismissing it.
- When a nav test asserts that a page is *not* built, update its list as pages ship (`e2e/phase2.spec.ts`).

- **Phase 5 model:** an issued invoice is ONE balanced entry (`kind=income`, classification business: Dr per-currency *Accounts receivable* system account, Cr income categories, Cr per-currency *Sales tax payable*); a payment is another (`kind=transfer`: Dr receiving account [+ fee expense], Cr receivable). Both system accounts are created lazily by `invoicing::{receivable_account,sales_tax_account}` (subtypes `receivable`, `sales_tax`, `is_system=1`, so they can't be edited/archived) and are excluded from valuations. Drafts live only in `invoices`/`invoice_lines`. Business reports filter `journal_entries.classification = 'business'`, so anything that creates a reversal MUST keep the original's classification (`journal::void_entry_tx` does; there is a regression test).
- Sales tax and totals: tax is per rate group, half-even, computed from stored line nets (`invoicing::compute_totals`); never recompute totals from floats or per line.
- Test-suite hygiene: e2e nav helpers use `exact: true`; when a page ships, remove it from the "not built" lists in `e2e/phase2.spec.ts` and `e2e/app.spec.ts`.

- Entries owned by invoices, payments, trades and valuations are changed only through their own modules; public `journal::replace_entry`/`void_entry` refuse them (`entry_owner`). Add any new owner table to `entry_owner`.
- Query cache: every successful mutation invalidates everything (`src/lib/queryClient.ts`). The e2e fake backend must throw like the real command (e.g. `loan_project` with no terms) or tests hide or invent crashes.
- Never use `window.confirm`; use `ConfirmDialog`. Dim with `text-muted`, not `opacity-*` (axe contrast).

- Build the app binary ONLY with `pnpm tauri build --no-bundle`. A plain `cargo build --release` omits Tauri's `custom-protocol` feature, so the binary loads `http://localhost:1420` and the window shows "Could not connect to localhost". `scripts/smoke.sh` cannot detect this (the error page also fires "page Finished"); look at the window.

## Git
Local commits on `main` (tracking `origin` = github.com/mikeholp87/ledgerflow). Phases 1-4 are pushed. The Phase 5 commits are **not pushed** — ask the user before pushing.

## Recommended next steps
See PROJECT_STATUS "Remaining tasks". Build and launch the release and click through the Phase 3-5 pages; try real bank files and real invoices; then Phase 6 (optional integrations, all off by default).
