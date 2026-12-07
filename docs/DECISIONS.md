# Decisions

| # | Decision | Why |
|---|---|---|
| 1 | Tauri **2.13 stable**, not 3.0 alpha | Alpha is not production-suitable. |
| 2 | `rusqlite` + `bundled-sqlcipher-vendored-openssl` | Same crypto on Linux/Windows, no system SQLCipher; needs perl+make to build. Licence expression includes "blessing" and "WTFPL" (SQLite/libtomcrypt public-domain style) — allowed in `deny.toml`. |
| 3 | `i64` minor units + `rust_decimal` for rates (TEXT) | Exact; JS receives minor as string. |
| 4 | Categories are income/expense **accounts** in one chart | Pure double-entry; reports are simple sums; no second source of truth. |
| 5 | Status lives on **postings** | Each side of a transfer clears independently at its own bank. |
| 6 | Void = reversal entry; edit = snapshot + replace | Preserves history and audit trail; no hard deletes. |
| 7 | FX via a Trading equity account, per-currency balancing | Every currency leg balances exactly; fees are explicit. |
| 8 | Denormalised `postings.entry_date` + covering indexes (trigger-maintained) | Measured: register 285 ms → 27 ms @100k, 12-month series 6.5 s → 48 ms. Rebuildable cache, not authority. |
| 9 | Running balances computed by indexed range sums, not window functions | Independent of filters; O(page) + one range scan. |
| 10 | Edited migration `0001` before first release | No shipped vaults exist; from now on append-only (checksummed). |
| 11 | TypeScript **5.9.3**, TanStack Table **v8.21** | `typescript-eslint` peers `<6.1`; v9 table is a rewrite — adopt deliberately later. Vite 8, React 19, Tailwind 4, Vitest 5. |
| 12 | shadcn-style primitives hand-written (Radix Dialog + native selects), not CLI-generated | Fewer deps; native selects are accessible and themed via `color-scheme`. |
| 13 | File dialogs from Rust; webview has `core:default` only | No fs plugin exposure. (`tauri-plugin-fs` is compiled as a dialog dependency but not initialised or granted.) |
| 14 | Demo vault uses a fixed, known passphrase | Synthetic data only; separate file; refused if not flagged `is_demo`. |
| 15 | Keyring auto-unlock deferred | Passphrase prompt only; nothing stored in plaintext. |
| 16 | e2e uses a fake in-page backend | Fast UI/a11y checks; Rust covered by its own tests; native smoke separately. |
| 17 | Flow metrics valued at period-end rate | Simple, documented; per-transaction historical valuation is future work. |
| 18 | Debug builds only verified natively; release built once for metrics | Packaging (deb/AppImage/msi/nsis) is Phase 7. |
