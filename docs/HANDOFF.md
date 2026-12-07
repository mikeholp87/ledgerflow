# Handoff (session 2 → next)

Read `CLAUDE.md`, then `docs/PROJECT_STATUS.md`. Everything below is verified unless marked.

## Where things are
- Rust: `crates/finance-core`, `crates/database` (migrations `0001_core.sql`, `0002_planning.sql`), `crates/ledger` (`tx.rs` builders, `journal.rs` write path, `balances.rs`, `register.rs`, **`budget.rs`, `recurring.rs`, `goals.rs`, `reconcile.rs`, `reports.rs`, `dateutil.rs`**, `demo.rs`, `examples/bench.rs`), `src-tauri/src/{commands,state,error,main,ipc_tests}.rs`.
- Frontend: `src/features/{onboarding,dashboard,accounts,transactions,budget,bills,goals,reconcile,reports,settings,roadmap}`, `src/components` (Shell, Chart lazy ECharts, CommandPalette, ui/), `src/lib/{ipc,money,dates,types}.ts`, `src/stores`.
- Tests: `crates/*/src/tests.rs`, `crates/ledger/tests/`, `src/**/*.test.ts(x)`, `e2e/`. CI: `.github/workflows/`.

## How to add a feature (pattern)
1. Pure/domain logic + SQL in `crates/ledger` with tests (acceptance + property where money moves).
2. New table/column → **new** numbered migration (next is `0003`); never edit `0001`/`0002`. Add a v(n-1)→v(n) upgrade test like `v1_vault_upgrades_to_current_schema…`.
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

## Git
Local commits on `main` (tracking `origin` = github.com/mikeholp87/moneydesk). Phase 1 was pushed on request; the Phase 2 commits are **not pushed** — ask the user before pushing.

## Recommended next steps
See PROJECT_STATUS "Remaining tasks". Start with Phase 2 reconciliation + recurring (they unlock scenarios I and the reconciled-status protection).
