# Testing

Run everything: `cargo test --workspace && pnpm typecheck && pnpm lint && pnpm test && pnpm test:e2e`.

| Suite | Where | Count (2026-12-07) | Covers |
|---|---|---|---|
| Rust unit | `finance-core` | 15 | currency table/exponents/serde, parse/format (no silent rounding), overflow, mismatch, rounding policies, USD→THB, `allocate`, proptest round-trips |
| Rust unit | `database` | 12 | encryption at rest, wrong/weak passphrase (file untouched), quoting/unicode passphrase, instance lock, rekey, FK/triggers, backup→preview→restore, tamper/garbage archives, restore destination safety, migration backup/rollback/newer-schema/checksum, backup pruning |
| Rust unit | `ledger` (dateutil) | 2 | month-end clamp, leap years, month arithmetic |
| Rust integration | `ledger/tests/acceptance.rs` | 17 | Scenarios A, B, D, G, H; FX fee in destination currency; refund + split exactness; invalid entries (unbalanced, bad date, wrong currency, zero, archived, reconciled-on-create); edit/revision/void; reconciled protection; register paging/running balance/search/LIKE-escaping; category & payee merge; account validation; monthly series; demo seed determinism; update builders |
| Rust integration | `ledger/tests/budgets.rs` | 10 (incl. 1 property × 16) | Scenario C, planner table/forecast, rollover modes, envelope (no money creation, cards, negative carry), zero-based, percentage, 50/30/20, method switching leaves ledger untouched, transfer/copy/suggest, annual/custom/scope/prior-year/missing rates |
| Rust integration | `ledger/tests/recurring.rs` | 10 (incl. 1 property) | Scenario I, drafts not payments, variable bills, overdue/snooze/skip, auto-post idempotency, pause/cancel/resume, lookback & end dates, custom intervals & validation, subscriptions & price changes & duplicates, detection |
| Rust integration | `ledger/tests/goals_recon.rs` | 10 | earmarks can't double count, over-allocation flag, progress math, multi-currency, projections; reconciliation exact-zero/protection, documented adjustment, audited reopen, credit-card sign, selection validation/cancel/stale status |
| Rust integration | `ledger/tests/reports.rs` | 9 | totals agree with ledger/dashboard, filters, drill-down sums, reproducibility + metadata, missing rates, budget vs actual, CSV formula-injection/quoting, HTML escaping, saved configs |
| Property (proptest) | `ledger/tests/properties.rs` | 1 (24 random histories) | every entry balances; ledger sums to zero; income/expense totals equal recorded; net worth moves by exactly income−expenses (transfers create no money); void keeps invariants |
| Rust unit | `importers` | 19 | amounts (thousands/decimal-comma/parentheses/trailing minus, ambiguity and over-precision rejected, 0-decimal currencies), dates (ISO, compact OFX with zone, month names, 2-digit years, impossible dates), encodings/BOM/binary rejection, CSV (delimiter and header detection, mapping suggestion, debit/credit and directed layouts, quoted newlines, real line numbers), OFX SGML/XML/multi-statement/investment skip/hostile entities, QIF splits/transfers |
| Rust integration | `ledger/tests/imports.rs` | 19 | scenarios E and F, multiplicity of id-less identical lines, conflicts, fuzzy match to manual entries (one-to-one), transfer matching + rollback, dependent-import guard, all-or-nothing commit/stale batch, reconciled blocks rollback, currency handling, rules (precedence, transfers, validation, regex safety), QIF split/transfer, review edits, profiles, XLSX container |
| Rust app crate | `src-tauri` | 8 (incl. 3 IPC round-trips) | fail-closed when locked, lock releases vault, path validation, settings whitelist, error-code mapping |
| Frontend unit/component | `src/**/*.test.ts(x)` (Vitest + RTL) | 16 | exact money parse/format (BigInt), dates, onboarding, wizard gating, shell navigation, error surfacing |
| E2E | `e2e/` (Playwright, system Chrome, in-page fake backend) | 19 | axe accessibility (onboarding + dashboard, dark/light), WCAG AA contrast on all pages in both themes, keyboard transaction entry + validation, no silent rounding, command palette, settings persistence |
| Native smoke | `scripts/smoke.sh` | 1 | real binary loads frontend and stays alive |
| Benchmarks | `cargo run --release -p ledger --example bench -- N` and `--example import_bench -- N` | — | see PROJECT_STATUS |

## Brief's acceptance scenarios
A ✅ · B ✅ · C ✅ · D ✅ · **E ✅** · **F ✅** · G ✅ · H ✅ · I ✅ (E/F in `ledger/tests/imports.rs` and through IPC).

## Not covered yet
Windows and other distros; the real Tauri window for Phase 2 pages (only the Phase 1 onboarding/dashboard were screenshot-checked natively; Phase 2 UI is verified with Playwright against a fake backend, and its Rust side by the integration tests); real-Tauri UI automation (e2e uses a fake backend; the Rust side is tested separately and the native binary is smoke-tested/screenshotted manually); interrupted-write/disk-full simulation beyond SQLite guarantees; parser fuzzing and real bank exports (importers are tested with synthetic files only); opening the XLSX output in a spreadsheet application.
Expected noise: SQLCipher prints `ERROR CORE … hmac check failed` to stderr during wrong-passphrase tests.
