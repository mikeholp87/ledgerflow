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
  // ---- Phase 2 fakes (stateful where the UI behaviour under test depends on it)
  const planned: Record<string, number> = { Housing: 100000, Groceries: 50000 }
  const actual: Record<string, number> = { Housing: 85000, Groceries: 32000 }
  const row = (id: number, name: string) => {
    const p = planned[name] ?? 0, a = actual[name] ?? 0, rem = p - a
    const used = p > 0 ? (Math.round((a * 1000) / p) / 10).toFixed(1).replace(/\.0$/, '') : null
    return { category_id: id, name, kind: 'expense', parent_id: null, planned: m(p), actual: m(a), carried_in: zero, remaining: m(rem), forecast: m(a), pct_used: used, status: rem < 0 ? 'over' : p > 0 && a / p >= 0.85 ? 'warning' : 'ok', prior_year_actual: m(0), percent: null, bucket: null }
  }
  const planner = () => {
    const rows = [row(20, 'Housing'), row(21, 'Groceries')]
    const pe = rows.reduce((s, r) => s + Number(r.planned.minor), 0), ae = rows.reduce((s, r) => s + Number(r.actual.minor), 0)
    return { budget: budget, period_key: '2026-12', from: '2026-12-01', to: '2026-12-31', rows, totals: { planned_income: zero, actual_income: m(500000), planned_expenses: m(pe), actual_expenses: m(ae) }, base_income: m(500000), zero_based: null, envelope: null, buckets: null, unbucketed_spending: null, missing_rates: [] }
  }
  const budget = { id: 1, name: 'Household', method: 'category', scope: 'all', period_kind: 'monthly', custom_start: null, custom_end: null, currency: 'USD', rollover_mode: 'none', start_period: '2026-01', is_archived: false }
  let occ: Record<string, unknown>[] = [
    { id: 1, schedule_id: 1, name: 'Rent', kind: 'expense', due_date: '2026-11-03', amount: m(145000), status: 'pending', payee: 'Landlord', account_name: 'Checking', to_account_name: null, category_name: 'Housing', variable: false, auto_post: false, is_subscription: false, snoozed_until: null, entry_id: null, overdue: true, due_soon: false },
    { id: 2, schedule_id: 2, name: 'Payroll', kind: 'income', due_date: '2099-01-01', amount: m(520000), status: 'pending', payee: 'Acme', account_name: 'Checking', to_account_name: null, category_name: 'Salary', variable: false, auto_post: false, is_subscription: false, snoozed_until: null, entry_id: null, overdue: false, due_soon: false },
  ]
  const cands = [
    { posting_id: 1, entry_id: 1, date: '2026-01-01', payee: null, memo: 'Opening balance', amount: m(100000), status: 'cleared', selected: false },
    { posting_id: 2, entry_id: 2, date: '2026-01-10', payee: 'Market', memo: '', amount: m(-20000), status: 'pending', selected: false },
  ]
  let reconOpen: number | null = null
  const reconView = () => {
    const sel = cands.filter((c) => c.selected).reduce((s, c) => s + Number(c.amount.minor), 0)
    const rec = { id: 1, account_id: 1, account_name: 'Checking', liability: false, statement_date: '2026-01-31', opening: zero, closing: m(80000), status: 'in_progress', adjustment_entry_id: null, note: '', created_at: '', completed_at: null, reopened_at: null, reopen_reason: null }
    return { reconciliation: rec, candidates: cands, summary: { statement_closing: m(80000), calculated_balance: m(sel), difference: m(80000 - sel), reconciled_balance: zero, opening_matches: true, outstanding_deposits: m(0), outstanding_payments: m(0), selected_count: cands.filter((c) => c.selected).length } }
  }
  Object.assign(handlers, {
    budgets_list: () => [budget], budget_planner: () => planner(),
    budget_set_allocation: (a: Record<string, any>) => { const name = a.categoryId === 20 ? 'Housing' : a.categoryId === 21 ? 'Groceries' : 'Other'; planned[name] = Number(a.planned.minor); return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    bills_overview: () => occ, schedules_list: () => [], subscriptions_summary: () => ({ rows: [], monthly_total: zero, annual_total: zero, renewals_next_30_days: 0, duplicates: [], missing_rates: [] }), recurring_detect: () => [],
    occurrence_confirm: (a: Record<string, any>) => { occ = occ.map((o) => (o.id === a.id ? { ...o, status: 'posted', overdue: false, entry_id: 99 } : o)); return 99 }, // eslint-disable-line @typescript-eslint/no-explicit-any
    goals_list: () => [{ goal: { id: 1, name: 'Emergency fund', target: m(1000000), deadline: '2027-06-01', priority: 1, status: 'active', monthly_contribution: m(50000), notes: '' }, allocated: m(250000), allocations: [{ account_id: 1, account_name: 'Checking', amount: m(250000) }], percent_funded: '25', remaining: m(750000), funded: false, months_left: 6, overdue: false, required_monthly: m(125000), estimated_completion: '2028-03-01', on_track: false, shortfall_monthly: m(75000), over_allocated_accounts: [], missing_rates: [] }],
    recon_status: () => [], recon_history: () => [], recon_open_session: () => reconOpen, recon_start: () => { reconOpen = 1; return 1 }, recon_view: () => reconView(),
    recon_select: (a: Record<string, any>) => { for (const c of cands) if (a.postingIds.includes(c.posting_id)) c.selected = a.selected; return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    recon_complete: () => { if (reconView().summary.difference.minor !== '0') return Promise.reject({ code: 'validation', message: 'the statement and your records differ' }); reconOpen = null; return null },
    report_kinds: () => [{ key: 'income_expense', title: 'Income and expenses' }, { key: 'cash_flow', title: 'Cash flow by month' }],
    report_saved_list: () => [],
    report_run: () => ({ meta: { kind: 'income_expense', title: 'Income and expenses', from: '2026-10-01', to: '2026-12-31', reporting_currency: 'USD', valuation_date: '2026-12-31', basis: 'Transactions as dated (cash basis); not a statutory financial statement', filters: { accounts: [], categories: [], payees: [], tags: [], classification: null, status: null }, generated_at: '2026-12-07T00:00:00Z', missing_data: ['No exchange rate for THB->USD: affected amounts are excluded.'], budget: null },
      columns: [{ key: 'category', label: 'Category', numeric: false }, { key: 'kind', label: 'Kind', numeric: false }, { key: 'amount', label: 'Amount (USD)', numeric: true }],
      rows: [{ cells: [{ t: 'text', v: 'Salary' }, { t: 'text', v: 'income' }, { t: 'money', v: m(500000) }], drill: { category_id: 11, payee_id: null, month: null }, emphasis: false }, { cells: [{ t: 'text', v: 'Total income' }, { t: 'empty' }, { t: 'money', v: m(500000) }], drill: null, emphasis: true }] }),
    report_drill: () => [{ entry_id: 5, date: '2026-12-01', payee: 'Acme', memo: 'Payroll', account: 'Checking', category: 'Salary', amount: m(500000) }],
  })
  // ---- Phase 3 fakes: one statement with a new line, a repeat, a possible duplicate and a possible transfer
  type FRow = Record<string, any> // eslint-disable-line @typescript-eslint/no-explicit-any
  let batches: FRow[] = []
  const batchRows: Record<number, FRow[]> = {}
  let committedFile = false
  let ruleList: FRow[] = []
  const mkRows = (dup: boolean): FRow[] => {
    const base = (id: number, row_no: number, date: string, minor: number, payee: string, ext: string): FRow => ({ id, row_no, date, amount: m(minor), payee, memo: '', external_id: ext, check_number: '', status: 'new', status_detail: '', decision: 'import', final_payee: payee, category_id: null, category_name: null, transfer_account_id: null, transfer_account_name: null, tags: [], classification: 'personal', split_count: 0, rule_id: null, rule_name: null, matched: null, entry_id: null })
    const rows = [base(1, 1, '2026-03-05', -450, 'COFFEE SHOP', 'A1'), base(2, 2, '2026-03-05', -450, 'COFFEE SHOP', 'A2'), base(3, 3, '2026-03-06', -2000, 'GROCER', 'A3'), base(4, 4, '2026-03-07', 50000, 'CARD PAYMENT', 'A4')]
    if (dup) return rows.map((r) => ({ ...r, status: 'duplicate', status_detail: 'this transaction id was already imported', decision: 'skip' }))
    rows[2] = { ...rows[2], status: 'possible_duplicate', status_detail: 'an entry with the same amount already exists within a few days', decision: 'match', matched: { entry_id: 7, date: '2026-03-05', payee: 'Grocer', memo: '', kind: 'expense' } }
    rows[3] = { ...rows[3], status: 'transfer_candidate', status_detail: 'looks like the other side of a transfer already imported as uncategorised', decision: 'import', matched: { entry_id: 8, date: '2026-03-07', payee: 'Card payment', memo: '', kind: 'expense' } }
    return rows
  }
  const countsOf = (rows: FRow[]) => { const c = (k: string, v: string) => rows.filter((r) => r[k] === v).length; return { total: rows.length, new: c('status', 'new'), duplicate: c('status', 'duplicate'), possible_duplicate: c('status', 'possible_duplicate'), transfer_candidate: c('status', 'transfer_candidate'), conflict: 0, wrong_currency: 0, will_import: c('decision', 'import'), will_skip: c('decision', 'skip'), will_match: c('decision', 'match'), will_transfer: c('decision', 'transfer') } }
  const batchOut = (b: FRow) => ({ ...b, counts: countsOf(batchRows[b.id] ?? []) })
  Object.assign(handlers, {
    choose_file: () => '/tmp/stmt.ofx',
    import_inspect: () => ({ file_name: 'stmt.ofx', format: 'ofx', size_bytes: 2048, csv: null, statements: [{ index: 0, format: 'ofx', account_ref: '••••1234', bank_id: '1', account_type: 'CHECKING', currency: 'USD', transactions: 4, errors: [], error_count: 0, warnings: [], ledger_balance: m(123456), balance_date: '2026-03-31', first_date: '2026-03-05', last_date: '2026-03-07', sample: [{ date: '2026-03-05', amount: m(-450), payee: 'COFFEE SHOP' }, { date: '2026-03-07', amount: m(50000), payee: 'CARD PAYMENT' }] }] }),
    import_stage: () => {
      const id = batches.length + 1
      const same = committedFile ? '2026-03-08T10:00:00Z' : null
      batches.push({ id, uuid: String(id), source_format: 'ofx', file_name: 'stmt.ofx', account_id: 1, account_name: 'Checking', currency: 'USD', status: 'staged', created_at: '2026-03-08T10:00:00Z', committed_at: null, rolled_back_at: null, rollback_reason: '', statement_balance: m(123456), statement_balance_date: '2026-03-31', parse_errors: [], warnings: [] })
      batchRows[id] = mkRows(committedFile)
      return { batch_id: id, same_file_committed_at: same, parse_error_count: 0 }
    },
    import_batch_get: (a: Record<string, any>) => batchOut(batches.find((b) => b.id === a.batchId)!), // eslint-disable-line @typescript-eslint/no-explicit-any
    import_batches: () => [...batches].reverse().map(batchOut),
    import_rows: (a: Record<string, any>) => (batchRows[a.batchId] ?? []).filter((r) => !a.status || r.status === a.status), // eslint-disable-line @typescript-eslint/no-explicit-any
    import_set_decision: (a: Record<string, any>) => { (batchRows[a.batchId] ?? []).forEach((r) => { if (a.rowIds.includes(r.id)) r.decision = a.decision }); return a.rowIds.length }, // eslint-disable-line @typescript-eslint/no-explicit-any
    import_set_row: (a: Record<string, any>) => { const r = batchRows[a.batchId]?.find((x) => x.id === a.rowId); if (r) { r.category_id = a.fields.category_id; r.transfer_account_id = a.fields.transfer_account_id } return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    import_set_category: (a: Record<string, any>) => { (batchRows[a.batchId] ?? []).forEach((r) => { if (a.rowIds.includes(r.id)) r.category_id = a.categoryId }); return a.rowIds.length }, // eslint-disable-line @typescript-eslint/no-explicit-any
    import_commit: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      const rows = batchRows[a.batchId] ?? []
      const b = batches.find((x) => x.id === a.batchId)!
      b.status = 'committed'; b.committed_at = '2026-03-08T10:05:00Z'; committedFile = true
      const n = (d: string) => rows.filter((r) => r.decision === d).length
      return { imported: n('import'), matched: n('match'), transferred: n('transfer'), skipped: n('skip'), unresolved_transfer_candidates: rows.filter((r) => r.status === 'transfer_candidate' && r.decision === 'import').length }
    },
    import_discard: (a: Record<string, any>) => { batches = batches.filter((b) => b.id !== a.batchId); return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    import_rollback: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      if (!String(a.reason).trim()) return Promise.reject({ code: 'validation', message: 'give a reason' })
      const b = batches.find((x) => x.id === a.batchId)!; b.status = 'rolled_back'; b.rollback_reason = a.reason; committedFile = false
      return { voided: 2, unlinked: 4, restored: 1 }
    },
    import_profiles: () => [], import_profile_save: () => 1, import_profile_delete: () => null,
    rules_list: () => ruleList,
    rule_create: (a: Record<string, any>) => { ruleList.push({ id: ruleList.length + 1, ...a.input }); return ruleList.length }, // eslint-disable-line @typescript-eslint/no-explicit-any
    rule_update: (a: Record<string, any>) => { ruleList = ruleList.map((r) => (r.id === a.id ? { id: a.id, ...a.input } : r)); return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    rule_delete: (a: Record<string, any>) => { ruleList = ruleList.filter((r) => r.id !== a.id); return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    rule_test: (a: Record<string, any>) => (String(a.payee).toLowerCase().includes('coffee') ? { category: 10, payee: null, tags: [], classification: null, transfer_account: null, rule_ids: [1] } : { category: null, payee: null, tags: [], classification: null, transfer_account: null, rule_ids: [] }), // eslint-disable-line @typescript-eslint/no-explicit-any
  })
  // ---- Phase 4 fakes: loans and debt planning
  let loanTerms: FRow | null = null
  const sched = (n: number): FRow[] => Array.from({ length: n }, (_, i) => ({ n: i + 1, date: `2027-${String((i % 12) + 1).padStart(2, '0')}-01`, payment: m(9000), interest: m(2000 - i * 10), principal: m(7000 + i * 10), extra: zero, balance: m(300000 - (i + 1) * 7000) }))
  const amort = (months: number): FRow => ({ rows: sched(months), regular_payment: m(9000), total_interest: m(12345), total_paid: m(312345), months, payoff_date: '2030-01-01', never_paid_off: false })
  Object.assign(handlers, {
    debts_overview: () => [
      { account_id: 2, name: 'Card', subtype: 'credit_card', owed: m(300000), annual_rate: null, min_payment: null, has_terms: false },
      { account_id: 3, name: 'Car loan', subtype: 'vehicle_loan', owed: m(1000000), annual_rate: '6', min_payment: m(20000), has_terms: true },
    ],
    loan_terms_get: () => loanTerms,
    loan_terms_set: (a: Record<string, any>) => { loanTerms = a.terms; return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    loan_terms_delete: () => { loanTerms = null; return null },
    loan_project: (a: Record<string, any>) => ({ terms: loanTerms, owed: m(300000), regular_payment: m(9000), next_payment_date: '2027-01-01', baseline: amort(36), with_extra: a.extra ? amort(30) : null, interest_saved: a.extra ? m(2500) : null, months_saved: a.extra ? 6 : null }), // eslint-disable-line @typescript-eslint/no-explicit-any
    loan_next_payment: () => ({ payment: m(9000), interest: m(1375), principal: m(7625) }),
    loan_quote: () => amort(360),
    debt_plan: () => {
      const r = (strategy: string, months: number, interest: number): FRow => ({ strategy, months, debt_free_date: `20${28 + Math.floor(months / 12)}-01-15`, total_interest: m(interest), total_paid: m(1300000 + interest), never: false, payoffs: [{ name: 'Card', month: 6, date: '2027-06-15', interest_paid: m(40000) }, { name: 'Car loan', month: months, date: '2029-01-15', interest_paid: m(interest - 40000) }], timeline: Array.from({ length: months }, (_, i) => ({ month: i + 1, date: '2027-01-15', paid: m(60000), interest: m(5000), balance_after: m(Math.max(0, 1300000 - (i + 1) * 55000)) })) })
      return { chosen: r('avalanche', 24, 150000), avalanche: r('avalanche', 24, 150000), snowball: r('snowball', 25, 162000), minimum_only: r('avalanche', 60, 400000) }
    },
  })
  // ---- Phase 4 fakes: valuations and net worth history
  let valuations: FRow[] = []
  let houseValue = 30000000
  Object.assign(handlers, {
    assets_overview: () => [{ account_id: 5, name: 'House', subtype: 'property', balance: m(houseValue), last_valuation_date: valuations.find((v) => !v.voided)?.date ?? null, last_value: valuations.find((v) => !v.voided)?.value ?? null }],
    valuations_list: () => valuations,
    valuation_record: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      const delta = Number(a.value.minor) - houseValue
      houseValue = Number(a.value.minor)
      const v = { id: valuations.length + 1, account_id: a.accountId, date: a.date, value: a.value, delta: m(delta), note: a.note, entry_id: 1, voided: false }
      valuations = [v, ...valuations]
      return v
    },
    valuation_void: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      if (!String(a.reason).trim()) return Promise.reject({ code: 'validation', message: 'give a reason' })
      const v = valuations.find((x) => x.id === a.valuationId)!; v.voided = true; houseValue -= Number(v.delta.minor); return null
    },
    net_worth_history: (a: Record<string, any>) => ({ // eslint-disable-line @typescript-eslint/no-explicit-any
      groups: ['Cash', 'Investments', 'Property and other', 'Liabilities'],
      missing_rates: a.months === 24 ? ['EUR->USD'] : [],
      points: Array.from({ length: a.months > 12 ? 12 : a.months }, (_, i) => { const prop = i === 11 ? houseValue : 30000000; return { month: `2026-${String(i + 1).padStart(2, '0')}`, assets: m(prop + 1000000 + i * 10000), liabilities_owed: m(500000), net_worth: m(prop + 500000 + i * 10000), groups: [m(1000000 + i * 10000), zero, m(prop), m(500000)] } }),
    }),
  })
  // ---- Phase 4 fakes: forecast
  Object.assign(handlers, {
    forecast_run: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      const r = a.request
      const dip = r.one_offs.length > 0 || (r.minimum_balance && Number(r.minimum_balance.minor) > 100000)
      const days = Array.from({ length: 31 }, (_, i) => ({ date: `2027-01-${String(i + 1).padStart(2, '0')}`, balance: m(dip && i > 10 ? -20000 : 150000 - i * 1000) }))
      return {
        currency: 'USD', start_date: '2027-01-01', end_date: '2027-01-31', accounts: [1], starting_balance: m(150000), ending_balance: m(dip ? -20000 : 120000), total_in: m(500000), total_out: m(530000 + (dip ? 140000 : 0)),
        baseline_total: r.baseline.kind === 'none' ? m(0) : m(90000), baseline_monthly: m(90000), days,
        events: [{ date: '2027-01-05', label: 'Payroll', amount: m(500000), source: 'schedule', estimated: false }, { date: '2027-01-10', label: 'Rent', amount: m(-145000), source: 'schedule', estimated: false }, ...r.one_offs.map((o: Record<string, any>) => ({ ...o, source: 'one_off', estimated: false }))], // eslint-disable-line @typescript-eslint/no-explicit-any
        months: [{ month: '2027-01', inflow: m(500000), outflow: m(530000), ending_balance: m(dip ? -20000 : 120000) }],
        lowest: { date: dip ? '2027-01-12' : '2027-01-31', balance: m(dip ? -20000 : 120000) },
        first_below_minimum: dip ? { date: '2027-01-12', balance: m(-20000) } : null,
        warnings: r.baseline.kind === 'none' ? ['no recurring schedules or future transactions exist, so the forecast only reflects the baseline'] : [],
        assumptions: ['Starts from today\'s ledger balance of the selected cash accounts.', 'Income is only counted when it is scheduled.'],
      }
    },
  })
  // ---- Phase 4 fakes: investments
  let secList: FRow[] = [{ id: 1, symbol: 'AAPL', name: 'Apple', currency: 'USD', kind: 'stock' }]
  let tradeList: FRow[] = []
  let heldQty = 0
  let refreshed = false
  const position = (): FRow => ({ holding_id: 1, brokerage_account_id: 1, brokerage_name: 'Checking', holding_account_id: 9, security_id: 1, symbol: 'AAPL', name: 'Apple', kind: 'stock', currency: 'USD', quantity: String(heldQty), cost_basis: m(heldQty * 15000), price: '170.00', price_date: '2020-01-01', market_value: m(heldQty * 17000), unrealized: m(heldQty * 2000), unrealized_pct: '13.3', book_value: m(refreshed ? heldQty * 17000 : heldQty * 15000), needs_refresh: !refreshed, realized: m(0), closed: heldQty === 0 })
  Object.assign(handlers, {
    securities_list: () => secList,
    security_create: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      if (secList.some((s) => s.symbol === String(a.symbol).toUpperCase())) return Promise.reject({ code: 'validation', message: `${String(a.symbol).toUpperCase()} already exists` })
      secList = [...secList, { id: secList.length + 1, symbol: String(a.symbol).toUpperCase(), name: a.name, currency: a.currency, kind: a.kind }]; return secList.length
    },
    price_set: () => null, prices_list: () => [{ date: '2020-01-01', price: '170.00' }],
    invest_buy: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      heldQty += Number(a.request.quantity); refreshed = false
      tradeList = [{ id: tradeList.length + 1, holding_id: 1, symbol: 'AAPL', brokerage_name: 'Checking', kind: 'buy', date: a.request.date, quantity: a.request.quantity, price: a.request.price, fee: a.request.fee, gross: m(Math.round(Number(a.request.quantity) * Number(a.request.price) * 100)), entry_id: 1, note: '', voided: false, realized_gain: null }, ...tradeList]
      return { txn_id: tradeList.length, entry_id: 1, gross: m(15000), cash: m(15000), realized_gain: null }
    },
    invest_sell: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      if (Number(a.request.quantity) > heldQty) return Promise.reject({ code: 'validation', message: `you hold ${heldQty} AAPL but are selling ${a.request.quantity}` })
      heldQty -= Number(a.request.quantity)
      tradeList = [{ id: tradeList.length + 1, holding_id: 1, symbol: 'AAPL', brokerage_name: 'Checking', kind: 'sell', date: a.request.date, quantity: a.request.quantity, price: a.request.price, fee: a.request.fee, gross: m(0), entry_id: 2, note: '', voided: false, realized_gain: m(2500) }, ...tradeList]
      return { txn_id: tradeList.length, entry_id: 2, gross: m(17000), cash: m(17000), realized_gain: m(2500) }
    },
    invest_void: (a: Record<string, any>) => { const t = tradeList.find((x) => x.id === a.txnId)!; t.voided = true; return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    portfolio: () => ({ as_of: '2020-01-02', positions: heldQty > 0 || tradeList.length ? [position()] : [], totals: heldQty > 0 ? [{ currency: 'USD', cost_basis: m(heldQty * 15000), market_value: m(heldQty * 17000), unrealized: m(heldQty * 2000), realized: m(0), unpriced: 0 }] : [], allocation: heldQty > 0 ? [{ kind: 'stock', currency: 'USD', value: m(heldQty * 17000), pct: '100.0' }] : [], realized_by_year: [] }),
    invest_trades: () => tradeList,
    invest_mark: () => { const r = heldQty > 0 && !refreshed ? [{ symbol: 'AAPL', holding_account_id: 9, from: m(heldQty * 15000), to: m(heldQty * 17000) }] : []; refreshed = true; return r },
  })
  // ---- Phase 4 fakes: retirement
  let savedPlans: FRow[] = []
  Object.assign(handlers, {
    retirement_defaults: () => ({ suggested_savings: m(25000000), missing_rates: [] }),
    retirement_saved_list: () => savedPlans,
    retirement_save: (a: Record<string, any>) => { savedPlans = [...savedPlans, { id: savedPlans.length + 1, name: a.name, scenario: a.scenario }]; return savedPlans.length }, // eslint-disable-line @typescript-eslint/no-explicit-any
    retirement_delete: (a: Record<string, any>) => { savedPlans = savedPlans.filter((p) => p.id !== a.id); return null }, // eslint-disable-line @typescript-eslint/no-explicit-any
    retirement_run: (a: Record<string, any>) => { // eslint-disable-line @typescript-eslint/no-explicit-any
      const sc = a.scenario
      const ok = Number(sc.spending_today.minor) <= 4000000
      const rows = Array.from({ length: 6 }, (_, i) => ({ age: sc.current_age + i, retired: i >= 3, start_balance: m(10000000 + i * 100000), contribution: m(i < 3 ? 500000 : 0), need: m(i >= 3 ? 400000 : 0), withdrawal: m(i >= 3 ? (ok ? 400000 : 300000) : 0), growth: m(100000), end_balance: m(10500000 + i * 100000), end_balance_real: m(9000000 + i * 90000) }))
      return {
        projection: { rows, balance_at_retirement: m(30000000), balance_at_retirement_real: m(20000000), depleted_age: ok ? null : 78, final_balance: m(ok ? 5000000 : 0), final_balance_real: m(ok ? 2500000 : 0), first_year_need: m(400000), success: ok },
        sustainable_spending_today: m(3800000), additional_annual_contribution_needed: ok ? m(0) : m(240000),
        sensitivity: [{ label: 'Returns 2 points lower', return_delta: '-2', depleted_age: 74, final_balance_real: m(0), success: false }, { label: 'As entered', return_delta: '0', depleted_age: ok ? null : 78, final_balance_real: m(ok ? 2500000 : 0), success: ok }, { label: 'Returns 2 points higher', return_delta: '2', depleted_age: null, final_balance_real: m(9000000), success: true }],
      }
    },
  })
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
