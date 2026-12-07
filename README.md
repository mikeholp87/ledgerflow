# LedgerFlow

Private, offline-first personal and small-business finance for Linux and Windows. Double-entry ledger underneath, a friendly interface on top. No account, no subscription, no telemetry.

> **Status: Phases 1–5 (secure core, budgeting, imports and rules, advanced planning, business).** Usable for bookkeeping, budgeting, bills, goals, reconciliation, reports, statement imports, loans and debt payoff, net-worth history, cash-flow forecasts, investment tracking, retirement scenarios, and small-business invoicing with profit and loss, sales tax and accountant exports. Bank sync and other integrations are **not built yet** — see [docs/ROADMAP.md](docs/ROADMAP.md). Not independently audited; see [SECURITY.md](SECURITY.md).

## What works today
- Encrypted vault (SQLCipher), passphrase change, auto-lock, daily verified backups, restore into a new vault
- Accounts (assets/liabilities, multi-currency), categories, payees, tags
- Income, expenses (split), refunds, transfers, currency transfers with fees, loan payments (principal/interest/fees), voiding, edit history
- Virtualized register with running balances, search and filters (100k+ transactions)
- Dashboard: net worth, cash, income/expenses, savings rate, charts with table alternatives, customizable per workspace
- Manual dated exchange rates; missing rates are flagged, never guessed
- **Budgets** (category, zero-based, envelope, percentage, 50/30/20, custom) with rollovers; **bills & subscriptions** with a calendar; **savings goals**; **bank reconciliation**; **reports** with filters, drill-down and CSV/HTML export
- Separate synthetic demo vault; light/dark/system theme, density, font size, reduced motion, keyboard shortcuts, command palette

## Run from source
```
bash scripts/setup-debian.sh       # checks prerequisites, installs nothing
pnpm install
pnpm tauri dev
```
Windows: `scripts/setup-windows.ps1` (not yet tested on Windows — see docs/PROJECT_STATUS.md).

## Test
```
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
pnpm typecheck && pnpm lint && pnpm test && pnpm test:e2e
```

## Docs
[Architecture](docs/ARCHITECTURE.md) · [Financial engine](docs/FINANCIAL_ENGINE.md) · [Database](docs/DATABASE_SCHEMA.md) · [Security](docs/SECURITY.md) · [Threat model](docs/THREAT_MODEL.md) · [Testing](docs/TESTING.md) · [Decisions](docs/DECISIONS.md) · [Research](docs/RESEARCH.md) · [Status](docs/PROJECT_STATUS.md)

MIT licensed. Original code and branding; no proprietary assets from other finance products.
