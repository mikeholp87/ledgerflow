import { Card, Badge } from '@/components/ui'

const PHASES: [string, 'done' | 'next' | 'later', string[]][] = [
  ['Phase 1 — Secure core (this release)', 'done', ['Encrypted vault, backup & restore', 'Accounts, categories, payees, tags', 'Double-entry transactions: income, expense, split, transfer, currency transfer, loan payment, refund', 'Transaction register (virtualized), dashboard, multi-currency valuation']],
  ['Phase 2 — Practical budgeting', 'done', ['Budgets: category, zero-based, envelope, percentage, 50/30/20, custom; rollovers; suggestions', 'Recurring bills, calendar, subscriptions, detection', 'Savings goals with earmarks and what-if projections', 'Bank reconciliation with audited reopen', 'Core reports with filters, drill-down, CSV and HTML export']],
  ['Phase 3 — Imports & automation', 'done', ['CSV / OFX / QFX / QIF import with duplicate detection and a review step', 'Transfer matching and import rollback', 'Transaction rules applied during import, XLSX report export', 'Not yet: PDF export (use Print in the report view), applying rules to existing transactions, undo of individual edits']],
  ['Phase 4 — Advanced planning', 'done', ['Loan amortization, extra-payment what-ifs and a debt payoff planner', 'Net worth history with dated asset valuations', 'Cash flow forecast with shortfall warnings', 'Investments with FIFO lots, cost basis and gains (prices are typed in)', 'Retirement scenarios', 'Not yet: stock splits, automatic prices, Monte Carlo, taxes in projections']],
  ['Phase 5 — Business', 'done', ['Clients, invoices with tax, payments, voiding and a printable copy', 'Business profit and loss, who owes you, sales tax owed', 'Tax labels on categories and a labelled summary', 'Accountant export (workbook and general ledger CSV)', 'Not yet: credit notes, recurring invoices, emailing invoices, payroll, inventory, time tracking, tax filing']],
  ['Phase 6 — Optional integrations', 'later', ['Bank sync providers, market prices, exchange-rate updates, local/optional AI assistant']],
]

export function Roadmap() {
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Roadmap</h1>
      <p className="mb-5 max-w-2xl text-sm text-muted">Features below are planned, not available yet. LedgerFlow only shows working features in its navigation.</p>
      <div className="grid gap-3 lg:grid-cols-2">
        {PHASES.map(([title, state, items]) => (
          <Card key={title} className="p-4">
            <div className="mb-2 flex items-center justify-between"><h2 className="font-medium">{title}</h2><Badge tone={state === 'done' ? 'good' : state === 'next' ? 'info' : 'neutral'}>{state === 'done' ? 'Available' : state === 'next' ? 'Next' : 'Planned'}</Badge></div>
            <ul className="list-disc space-y-1 pl-5 text-sm text-muted">{items.map((i) => <li key={i}>{i}</li>)}</ul>
          </Card>
        ))}
      </div>
    </div>
  )
}
