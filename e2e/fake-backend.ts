/* Runs inside the page: a tiny in-memory stand-in for the Rust backend so the real React UI can be
   exercised in a normal browser. The Rust side is covered by cargo tests; this checks UI behaviour only. */
export function installFakeBackend() {
  const m = (minor: number | string, currency = 'USD') => ({ currency, minor: String(minor) })
  const ws = { name: 'E2E', reporting_currency: 'USD', country: '', date_format: 'YYYY-MM-DD', fiscal_year_start_month: 1, budgeting_method: 'category', is_demo: true, path: '/tmp/e2e.lfvault' }
  const acct = (id: number, name: string, kind: string, subtype: string) => ({ id, uuid: String(id), kind, subtype, name, parent_id: null, currency: 'USD', institution: '', masked_number: '', credit_limit: null, interest_rate: null, notes: '', icon: '', color: '', group_name: '', is_system: false, is_archived: false, include_in_budget: true, include_in_networth: true })
  const cat = (id: number, name: string, kind: string) => ({ ...acct(id, name, kind, 'category'), currency: null })
  const accounts = [acct(1, 'Checking', 'asset', 'checking'), acct(2, 'Card', 'liability', 'credit_card')]
  const cats = [cat(10, 'Groceries', 'expense'), cat(11, 'Salary', 'income')]
  let balance = 100000
  let nextId = 100
  const rows: Record<string, unknown>[] = [{ entry_id: 1, posting_id: 1, date: '2026-01-01', kind: 'opening', payee: null, memo: 'Opening balance', reference: '', amount: m(100000), running_balance: m(100000), status: 'cleared', counter: 'Opening Balances', tags: [], voided: false }]
  const zero = m(0)
  const handlers: Record<string, (a: Record<string, any>) => unknown> = { // eslint-disable-line @typescript-eslint/no-explicit-any
    currencies_list: () => [{ code: 'USD', exponent: 2 }, { code: 'THB', exponent: 2 }],
    recent_vaults: () => [], app_info: () => ({ version: '0.1.0', os: 'linux', unlocked: true, autolock_minutes: 15 }), touch_activity: () => null,
    demo_open: () => ({ workspace: ws, warnings: [] }), settings_get: () => ({}), payees_list: () => [], tags_list: () => [],
    accounts_overview: () => ({ accounts, balances: accounts.map((a) => ({ account_id: a.id, kind: a.kind, subtype: a.subtype, currency: 'USD', ledger: m(a.id === 1 ? balance : 0), cleared: m(100000), reconciled: zero, owed: a.kind === 'liability' ? zero : null, include_in_networth: true })) }),
    categories_list: () => cats,
    dashboard: () => ({ reporting_currency: 'USD', net_worth: { as_of: '2026-12-31', net_worth: m(balance), assets: m(balance), liabilities_owed: zero, available_cash: m(balance), missing_rates: [] }, flow: { income: m(500000), expenses: m(100000), net_cash_flow: m(400000), savings_rate_pct: '80.0', by_category: [{ category_id: 10, name: 'Groceries', amount: m(100000) }], missing_rates: [] }, series: ['2026-10', '2026-11', '2026-12'].map((month, i) => ({ month, income: m(500000), expenses: m(100000 + i * 1000), net_worth: m(100000 * (i + 1)) })), recent: [], accounts: [], warnings: [] }),
    register_page: () => ({ rows: [...rows].reverse(), next: null }),
    tx_expense: (a) => {
      const req = a.req
      const total = req.splits.reduce((s: number, l: { amount: { minor: string } }) => s + Number(l.amount.minor), 0)
      if (total <= 0) return Promise.reject({ code: 'validation', message: 'split amount must be greater than zero' })
      balance -= total
      const id = nextId++
      rows.push({ entry_id: id, posting_id: id, date: req.meta.date, kind: 'expense', payee: req.meta.payee, memo: req.meta.memo, reference: '', amount: m(-total), running_balance: m(balance), status: 'pending', counter: 'Groceries', tags: [], voided: false })
      return id
    },
  }
  ;(window as any).__TAURI_INTERNALS__ = { // eslint-disable-line @typescript-eslint/no-explicit-any
    invoke: async (cmd: string, args: Record<string, unknown>) => {
      const h = handlers[cmd]
      if (!h) throw { code: 'internal', message: `unmocked command ${cmd}` }
      return h(args ?? {})
    },
    transformCallback: () => 0,
    metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
  }
}
