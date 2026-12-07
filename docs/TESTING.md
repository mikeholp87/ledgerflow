# Testing

Run everything: `cargo test --workspace && pnpm typecheck && pnpm lint && pnpm test && pnpm test:e2e`.

| Suite | Where | Count (2026-12-07) | Covers |
|---|---|---|---|
| Rust unit | `finance-core` | 15 | currency table/exponents/serde, parse/format (no silent rounding), overflow, mismatch, rounding policies, USD→THB, `allocate`, proptest round-trips |
| Rust unit | `database` | 11 | encryption at rest, wrong/weak passphrase (file untouched), quoting/unicode passphrase, instance lock, rekey, FK/triggers, backup→preview→restore, tamper/garbage archives, restore destination safety, migration backup/rollback/newer-schema/checksum, backup pruning |
| Rust integration | `ledger/tests/acceptance.rs` | 16 | Scenarios A, B, D, G, H; FX fee in destination currency; refund + split exactness; invalid entries (unbalanced, bad date, wrong currency, zero, archived, reconciled-on-create); edit/revision/void; reconciled protection; register paging/running balance/search/LIKE-escaping; category & payee merge; account validation; monthly series; demo seed determinism; update builders |
| Property (proptest) | `ledger/tests/properties.rs` | 1 (24 random histories) | every entry balances; ledger sums to zero; income/expense totals equal recorded; net worth moves by exactly income−expenses (transfers create no money); void keeps invariants |
| Rust app crate | `src-tauri` | 5 | fail-closed when locked, lock releases vault, path validation, settings whitelist, error-code mapping |
| Frontend unit/component | `src/**/*.test.ts(x)` (Vitest + RTL) | 11 | exact money parse/format (BigInt), dates, onboarding, wizard gating, shell navigation, error surfacing |
| E2E | `e2e/` (Playwright, system Chrome, in-page fake backend) | 8 | axe accessibility (onboarding + dashboard, dark/light), WCAG AA contrast on all pages in both themes, keyboard transaction entry + validation, no silent rounding, command palette, settings persistence |
| Native smoke | `scripts/smoke.sh` | 1 | real binary loads frontend and stays alive |
| Benchmarks | `cargo run --release -p ledger --example bench -- N` | — | see PROJECT_STATUS |

## Brief's acceptance scenarios
A ✅ · B ✅ · C ⏳ (needs Phase 2 budgets) · D ✅ · E ⏳ (Phase 3 imports) · F ⏳ (Phase 3) · G ✅ · H ✅ · I ⏳ (Phase 2 recurring). Pending ones are **not** faked.

## Not covered yet
Windows and other distros; real-Tauri UI automation (e2e uses a fake backend; the Rust side is tested separately and the native binary is smoke-tested/screenshotted manually); interrupted-write/disk-full simulation beyond SQLite guarantees; import fuzzing (no importers yet).
Expected noise: SQLCipher prints `ERROR CORE … hmac check failed` to stderr during wrong-passphrase tests.
