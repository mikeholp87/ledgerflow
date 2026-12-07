# LedgerFlow — agent guide (Codex / other agents)

Offline-first personal/small-business finance desktop app. Tauri v2 + Rust (authoritative) + React/TypeScript.
Product name **LedgerFlow**; repository name `ledgerflow`. Read `docs/PROJECT_STATUS.md` and `docs/HANDOFF.md` first.

## Architecture (one line each; details in docs/ARCHITECTURE.md)
- `crates/finance-core` — `Currency`, `Money` (i64 minor units), `RoundingPolicy`; `rust_decimal` for rates. No floats.
- `crates/importers` — pure CSV/OFX/QFX/QIF parsers (bytes → `ParsedStatement`); no DB, no I/O.
- `crates/database` — SQLCipher vault (open/create/rekey), forward-only migrations, verified backup/restore archive.
- `crates/ledger` — double-entry engine: accounts/categories/payees/tags, entry builders, edit/void with revisions, balances, register, dashboard metrics, rates, demo seed, **budgets, recurring schedules, goals, reconciliation, reports, imports (stage/commit/rollback), rules, XLSX export, loans/debt planner, valuations + net-worth history, forecast, investments (FIFO lots), retirement, business (clients, invoices, business reports, accountant export)**.
- `src-tauri` — typed IPC commands, vault state, auto-lock, auto-backup. **Only** bridge to the webview.
- `src/` — React UI. Presents and collects; never decides financial truth.

## Financial correctness rules (non-negotiable)
1. Never use `f32/f64` for money, rates or quantities in Rust (`clippy::float_arithmetic = deny`). In TS use `src/lib/money.ts` (BigInt/decimal strings); `Number()` only for chart display.
2. Every journal entry balances to zero **per currency**. Debit = positive, credit = negative.
3. Balances are always derived from postings. Never add a stored balance column.
4. Posted entries are never deleted. Edit = revision snapshot + replace; delete = void via reversal entry.
5. Reconciled postings are protected (trigger + service checks).
6. Never value a missing exchange rate as 0 or 1:1; report it (`missing_rates`).
7. Rounding is always explicit (`RoundingPolicy`). Parsing user amounts never rounds silently.
8. Transfers and card/loan principal repayments must never appear as income/expense.
9. Budgets, schedules and goals are planning records: they never write ledger rows. A scheduled bill is a draft until a real transaction is recorded; never initiate payments.
10. Reconciliation differences are closed only by a visible, documented adjustment entry; reopening is audited.
11. Every new IPC command needs a call in `src-tauri/src/ipc_tests.rs` using the TS client's camelCase argument names.
12. Imports never write the ledger until confirmed; an institution transaction id may be posted at most once per account; lines in another currency are never converted; rollback voids by reversal and is audited.
13. Projections (loans, forecast, retirement) never write the ledger. Valuations and investment trades do, only as balanced entries; gains reach net worth through the Valuation Adjustments equity account and are never income. Valuations/trades are date-ordered per account; only the latest can be voided.
14. Invoices: drafts never touch the ledger; issuing posts one balanced business entry (receivable / income / sales tax); payments are applied through the invoice (never also recorded as income); issued invoices are immutable and numbers are never reused; anything that creates a reversal must keep the original entry's classification.

## Security rules
- No arbitrary SQL/shell/filesystem exposure to the webview; add a **typed** command instead. Keep `capabilities/default.json` minimal (`core:default`).
- All command inputs validated in Rust. Settings keys are whitelisted. File paths must be absolute with the right extension.
- Never log passphrases/keys/amounts. `Passphrase` is zeroizing and has no `Debug` leak.
- Never overwrite or delete user vaults/backups. Failed create may remove only the file it just created.
- No telemetry/background network. Optional integrations (bank sync, rates, AI) are off by default and need explicit opt-in.
- Do not commit real financial data, keys, passphrases or vault files. Use synthetic fixtures only.

## Commands
```
pnpm install
pnpm tauri dev                 # run app (needs dist/ once for cargo: pnpm build)
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace         # unit + integration + property tests
pnpm typecheck && pnpm lint && pnpm test
pnpm test:e2e                  # Playwright (system Chrome) with in-page fake backend
pnpm tauri build --debug --no-bundle && pnpm smoke
cargo run --release -p ledger --example bench -- 100000
cargo audit && cargo deny check
```
Note: in this environment a shell hook rewrites `cargo`/`npx` output; use `rtk proxy <cmd>` or `node node_modules/eslint/bin/eslint.js .` for raw output.

## Conventions
- Rust: `unsafe` forbidden; `unwrap/expect/indexing` warn-level (allowed in tests). Errors are typed (`thiserror`) and map to stable `CmdError.code`s.
- Migrations: **append only** (next is `0010`; add a vN→vN+1 upgrade test) under `crates/database/migrations/`; never edit an applied one (checksummed). Pre-1.0 caveat: `0001` was edited before any release.
- Dependencies: check licence (`cargo deny`), advisories (`cargo audit`), maintenance. TypeScript is pinned to 5.9.x (typescript-eslint support); TanStack Table to v8.
- UI: Tailwind tokens in `src/styles/index.css`; components in `src/components/ui`. Every control needs a label; every chart needs a table alternative.
- Do not show unfinished features as working navigation; list them on the Roadmap page.

## Prohibited shortcuts
Mock data in real vaults · `unwrap()` on user input · SQL string-building with user values · skipping tests for "UI-only" changes ·
claiming a feature works without a test · silent rounding · hard-deleting ledger rows · editing applied migrations after release ·
copying proprietary code/assets from other finance apps.

## Definition of done
Backend works · UI works · calculations correct and tested · persists across restart · validated input · errors surfaced ·
security boundaries respected · tests pass · docs + `PROJECT_STATUS.md`/`HANDOFF.md` updated · accessibility considered · no placeholder buttons.

## End-of-session ritual
Update `docs/PROJECT_STATUS.md` and `docs/HANDOFF.md` with: completed work, files changed, tests run + real results, known bugs, security concerns, remaining tasks, decisions, next steps. Never fabricate results.
