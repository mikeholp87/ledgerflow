# Database schema (v9)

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

## Schema v3 (`0003_imports.sql`)
`import_batches` (file name + SHA-256, target account, status staged/committed/rolled_back/discarded, statement balance, parse errors/warnings, rollback reason) · `import_rows` (one per statement line: parsed fields, fingerprint, status, matched entry, decision, category/transfer/tags/splits, created entry, undo data) · `import_links` (statement line ↔ ledger entry; **partial UNIQUE (account_id, external_id) WHERE active** is the database guarantee that an institution id is never posted twice; deactivated on rollback) · `import_profiles` (saved CSV mappings) · `transaction_rules` (conditions/actions as JSON validated in Rust). Staging tables never affect balances.
Upgrade path tested: v1 vault → v3 keeps data and writes `<vault>.pre-migration-v1.lfbackup`.

## Schema v4–v7 (Phase 4)
`0004_loans`: `loan_terms` (one row per liability account: original principal, APR text, term, optional contract payment, first payment date, extra monthly). `0005_valuations`: `account_valuations` (value, delta posted, linked adjustment entry, voided flag). `0006_investments`: `securities`, `security_prices` (decimal text, one per day), `holdings` (brokerage account × security → its own asset account), `investment_txns` (buy/sell with quantity, price, fee, gross, linked entry, voided), `investment_lots` (remaining quantity and cost; FIFO), `lot_disposals` (cost and net proceeds per lot per sale). `0007_retirement`: `retirement_scenarios` (JSON inputs). Only valuations and trades create ledger entries; loans, forecast and retirement are derived/planning only. The "Valuation Adjustments" equity account is created lazily (no migration), because `init_chart` skips existing vaults.

## Schema v8–v9 (Phase 5)
`0008_business`: `business_profile` (single row, defaults inserted by the migration), `clients` (unique case-insensitive name, never deleted), `tax_rates`, `invoices` (draft/issued/void; number assigned only when issued and unique; CHECKs tie number and ledger entry to status), `invoice_lines` (quantity, unit price, per-line tax rate/name, category, stored net), `invoice_payments` (amount applied, fee, receiving account, linked entry, voided flag). `0009_tax_labels`: `category_tax_labels`. Receivable and sales-tax accounts are ordinary `accounts` rows (`is_system = 1`, subtypes `receivable` / `sales_tax`, one per currency) created on first use.

Planned tables (not yet created): attachments, bank connections.
