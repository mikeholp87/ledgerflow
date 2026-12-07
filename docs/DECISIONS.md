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
| 19 | Budgets/schedules/goals are planning tables that never write ledger rows | Switching methods or deleting a plan can't corrupt the books; only `confirm`/reconciliation adjustments create entries, visibly. |
| 20 | Envelope "unassigned" = budgetable cash − Σ envelopes; allocations that would make it negative are rejected | Prevents creating money; consistent with card spending/payments (card payment is a transfer). |
| 21 | Overspent envelopes carry negative (not auto-reset) | Explicit and auditable; the user decides how to cover it. |
| 22 | Recurring occurrences are drafts with an idempotency key; auto-post is opt-in per schedule and never for variable bills | A scheduled bill is never "paid" by itself; duplicate generation is impossible. |
| 23 | Month-end rule: keep anchor day, clamp to last day, compute from anchor (no drift) | Predictable (Jan 31 → Feb 28 → Mar 31). |
| 24 | Dates have no time zone; UI supplies "today" | Avoids tz-shift bugs for bills due on a calendar day. |
| 25 | Goal allocations are earmarks bounded by account balance | One balance can't fund two goals; no fake "transfers". |
| 26 | Reconciliation closes differences only with a visible, documented adjustment entry; reopen = latest only, with reason, audited | No hidden balancing entries (brief §15). |
| 27 | Report export dialog is opened from Rust; CSV sanitises text cells only; HTML is script-free | Webview never supplies a file path; spreadsheet formula injection neutralised without corrupting numbers (a test caught the first version sanitising negatives). |
| 28 | XLSX/PDF exports deferred to Phase 3 | CSV/HTML cover Phase 2; avoids heavy dependencies before need. |
| 29 | IPC tested end-to-end with Tauri's mock runtime | Verifies argument naming/serialisation for every command against the real backend. |
| 30 | Importers are a separate pure crate (bytes → typed rows) | No DB/network/filesystem in parsers keeps them testable and the attack surface small; staging and posting stay in `ledger`. |
| 31 | Staged rows are not ledger rows; commit is one transaction through the normal write path | A half-reviewed import can't change a balance; a failure leaves nothing behind. |
| 32 | Institution id dedup is per account and backed by a partial unique index; id-less lines use fingerprints compared with multiplicity | Scenario F (identical purchases, different ids) and re-importing a file that legitimately contains two identical lines both work; the DB refuses double posting even if app logic regressed. |
| 33 | Fuzzy matches are shown, never silently dropped; default is to *link* (mark cleared) rather than skip | Linking changes no amount, so a wrong guess is harmless and visible; skipping could lose a real transaction. |
| 34 | Transfer candidates only come from *uncategorised* counterparts and are never converted without a choice | A categorised expense was categorised on purpose; conversion is a visible, revisioned edit and is reversible by rollback. |
| 35 | Rollback voids by reversal and is refused for reconciled/edited-since/depended-on entries | Consistent with "no hard deletes"; avoids undoing on top of later work. |
| 36 | A statement must match the target account's currency; other-currency lines are held, not converted | No invented exchange rates; the user imports each currency into its own account. |
| 37 | Rules run only on lines being imported; regex uses the linear-time `regex` crate with size limits | Rules can't rewrite posted history; a hostile or careless pattern can't hang the app. |
| 38 | XLSX via `rust_xlsxwriter` (MIT/Apache); PDF not implemented | Text as string cells (no formula execution); PDF needs font embedding for non-Latin payees, so printing the HTML report is the honest option for now. |
| 39 | `0003_imports.sql` was edited (one index added, then removed) before it was ever pushed or applied | Pre-release only; applied migrations remain immutable after release. |

