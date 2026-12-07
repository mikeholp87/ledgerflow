# Database schema (v2)

SQLCipher 4.20 (AES-256, page HMAC, PBKDF2-HMAC-SHA512 256k iterations by SQLCipher default), WAL, `synchronous=FULL`, `foreign_keys=ON`, `busy_timeout=5000`. Source: `crates/database/migrations/0001_core.sql`.

```
workspace(1) ─┐
currencies ◄── accounts ◄── postings ──► journal_entries ──► payees
              (assets, liabilities,        │   │  ▲
               equity, income, expense)    │   │  └ reverses_entry_id / voided_by_entry_id
                                           │   └─► transaction_revisions (append-only)
                                           └─► transaction_tags ──► tags
exchange_rates · application_settings · audit_events · schema_migrations
```

- **accounts** — one chart of accounts. `kind` ∈ asset/liability/equity/income/expense; income/expense rows are the user-facing *categories* (`parent_id` hierarchy). Real accounts require a currency; categories/equity have `NULL` (any currency). Unique `(kind, parent, lower(name))`. System rows (`is_system=1`): Opening Balances, Currency Trading, Balance Adjustments, Interest and fees, Uncategorized, Uncategorized income.
- **journal_entries** — date, kind, payee, memo, reference, `exchange_rate` (TEXT), classification, `revision`, reversal links, timestamps. Dates are `YYYY-MM-DD` with a GLOB check.
- **postings** — signed `amount_minor` (≠0), `currency`, `status` (pending/cleared/reconciled), `position`, and `entry_date` (**denormalised** copy kept by triggers purely for covering indexes; rebuildable).
- **Triggers:** posting currency must match account currency; no postings to archived accounts; reconciled postings can't be deleted or have amount/account/currency/entry changed; revisions can't be updated/deleted; `entry_date` propagates.
- **Indexes:** `postings_register (account_id, entry_date, entry_id, id, amount_minor, status)` for paging, running balances and balances; `postings_by_date (entry_date, account_id, currency, amount_minor)` for reports; `journal_entries (entry_date, id)`.
- **No stored balances.** Anything cached must be rebuildable.
- **Retention/deletion:** posted rows are never deleted; categories/accounts/payees are archived/aliased. Backups pruned only by retention setting and only `ledgerflow-*.lfbackup`.
- **Migrations:** forward-only, checksummed in `schema_migrations`; a newer DB than the app refuses to open; before applying pending migrations to an existing vault a verified backup `<vault>.pre-migration-vN.lfbackup` is written; a failing migration rolls back and the file is never recreated.

## Schema v2 (`0002_planning.sql`)
`budgets` · `budget_allocations (budget, category, period_key, planned_minor ≥ 0, percent)` · `category_buckets` · `recurring_schedules` · `schedule_price_changes` · `scheduled_occurrences` (UNIQUE idempotency key and (schedule, due_date); CHECK posted ⇔ entry_id set) · `savings_goals` · `goal_allocations` (earmarks) · `goal_events` (progress history) · `reconciliations` (partial UNIQUE index: one in-progress per account) · `reconciliation_items` · `saved_reports`. Planning rows never reference ledger balances; occurrences/reconciliations link to entries/postings by id only.
Upgrade path tested: a real v1 vault opens, gets a verified `<vault>.pre-migration-v1.lfbackup`, migrates to v2 and keeps its data.

Planned tables (not yet created): loans, securities/lots, invoices/clients, import batches, rules, attachments, bank connections.
