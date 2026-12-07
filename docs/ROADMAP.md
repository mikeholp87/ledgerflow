# Roadmap

- **Phase 0/1 — done (this release):** research, architecture, encrypted vault, ledger engine, accounts/categories/payees, register, dashboard, backup/restore, demo vault. Gaps inside Phase 1 are listed in PROJECT_STATUS (bulk edit, undo/redo, saved searches, tour, column customization).
- **Phase 2 — done:** budgets (all six methods, rollovers, suggestions), recurring bills + calendar + subscriptions (idempotent occurrences, month-end policy), savings goals (earmarks, what-if), reconciliation, core reports (CSV/HTML). Scenarios C and I pass.
- **Phase 3 — done:** CSV/OFX/QFX/QIF import with exact-ID and fingerprint de-dup + review queue, transfer matching, import rollback, rules engine, XLSX export, multi-currency statement handling. Scenarios E and F pass. Follow-ups: real-bank-file hardening, rules on existing transactions, PDF export.
- **Phase 4 — done:** loan amortization and debt payoff planner, cash-flow forecast, net-worth history with dated valuations, investments (FIFO lots, cost basis, gains, mark-to-market), deterministic retirement scenarios. Follow-ups: stock splits and specific-lot selling, price import, planner custom order in the UI, saved forecast assumptions, Monte Carlo (if ever wanted)..
- **Phase 5 — done:** business profile, clients, tax rates, invoices (issue/pay/void, per-rate tax, printable copy), business P&L, aging, sales tax, tax labels and summary, accountant workbook + ledger CSV. Follow-ups: credit notes, recurring invoices, forecast of expected receipts, client statements, PDF.
- **Phase 6:** optional bank sync providers, exchange-rate/market-data adapters, optional local/remote AI (read-only first).
- **Phase 7:** security & financial-integrity review, accessibility audit, Windows/Linux packaging, signing, benchmarks on Windows.
- **Phase 8:** sync, more adapters, regional planning.
