# Handoff (session 1 → next)

Read `CLAUDE.md`, then `docs/PROJECT_STATUS.md`. Everything below is verified unless marked.

## Where things are
- Rust: `crates/finance-core`, `crates/database` (migration `migrations/0001_core.sql`), `crates/ledger` (`tx.rs` builders, `journal.rs` write path, `balances.rs`, `register.rs`, `demo.rs`, `examples/bench.rs`), `src-tauri/src/{commands,state,error,main}.rs`.
- Frontend: `src/features/{onboarding,dashboard,accounts,transactions,settings,roadmap}`, `src/components` (Shell, Chart lazy ECharts, CommandPalette, ui/), `src/lib/{ipc,money,dates,types}.ts`, `src/stores`.
- Tests: `crates/*/src/tests.rs`, `crates/ledger/tests/`, `src/**/*.test.ts(x)`, `e2e/`. CI: `.github/workflows/`.

## How to add a feature (pattern)
1. Pure/domain logic + SQL in `crates/ledger` with tests (acceptance + property where money moves).
2. New table/column → **new** numbered migration; never edit `0001` now.
3. Typed command in `src-tauri/src/commands.rs`, register in `main.rs`; mirror the type in `src/lib/types.ts` and wrapper in `ipc.ts` (JS arg names are camelCase of Rust param names).
4. UI + Vitest/e2e; update docs and `PROJECT_STATUS.md`.

## Gotchas
- `cargo` and `npx` output is rewritten by an `rtk` hook here; `rtk proxy cargo …` gives raw output. `pnpm lint` also hits it; run `node node_modules/eslint/bin/eslint.js .`.
- `pnpm build` must have produced `dist/` before plain `cargo clippy/test -p ledgerflow` (Tauri's `generate_context!`).
- Tauri commands must stay `async` (sync ones run on the main thread).
- WebKitGTK is Wayland-native: `xdotool` can't see/click the window; screenshots via `spectacle -b -n -f -o file.png`.
- SQLCipher logs `ERROR CORE hmac check failed` on wrong-key tests — expected.
- pnpm 12 reports `@tanstack/react-table skills` awaiting build-script approval; not needed.

## Git
Local commits on `main` (tracking `origin` = github.com/mikeholp87/moneydesk). The first doc commit was pushed on request; later commits were **not pushed** — ask the user before pushing.

## Recommended next steps
See PROJECT_STATUS "Remaining tasks". Start with Phase 2 reconciliation + recurring (they unlock scenarios I and the reconciled-status protection).
