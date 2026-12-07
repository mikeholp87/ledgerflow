import { useEffect, useMemo, useState } from 'react'
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Calculator, Pencil, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney, parseAmount } from '@/lib/money'
import { today } from '@/lib/dates'
import type { Account, Amortization, DebtRow, DebtStrategy, LoanTerms, PlanResult, QuoteRequest } from '@/lib/types'
import { Badge, Button, Card, ConfirmDialog, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

const RATE_RE = /^\d{1,3}(\.\d{1,4})?$/
const addMonths = (iso: string, n: number) => {
  const d = new Date(`${iso}T00:00:00`)
  d.setMonth(d.getMonth() + n)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-01`
}

export function Debt() {
  const [tab, setTab] = useState<'loans' | 'planner'>('loans')
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Debt and Loans</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        Plan payoffs and see what extra payments save. Everything here is a projection from your ledger and the terms you enter; it never moves money or posts transactions.
        Interest is estimated monthly, so lender statements may differ by a little.
      </p>
      <div role="tablist" aria-label="Debt views" className="mb-4 flex gap-1 border-b border-border">
        {([['loans', 'Loans'], ['planner', 'Payoff planner']] as const).map(([id, label]) => (
          <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}
            className={`-mb-px border-b-2 px-3 py-2 text-sm ${tab === id ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-fg'}`}>{label}</button>
        ))}
      </div>
      {tab === 'loans' ? <Loans /> : <Planner />}
    </div>
  )
}

// ------------------------------------------------------------------ schedule table

function ScheduleTable({ a, label }: { a: Amortization; label: string }) {
  const [all, setAll] = useState(false)
  const rows = all ? a.rows : a.rows.slice(0, 12)
  return (
    <div>
      <table aria-label={label} className="w-full min-w-[40rem] text-sm">
        <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">#</th><th>Date</th><th className="text-right">Payment</th><th className="text-right">Interest</th><th className="text-right">Principal</th><th className="text-right">Extra</th><th className="text-right">Balance</th></tr></thead>
        <tbody>{rows.map((r) => (
          <tr key={r.n} className="border-b border-border"><td className="p-1">{r.n}</td><td>{r.date}</td>
            <td className="num text-right">{formatMoney(r.payment)}</td><td className="num text-right">{formatMoney(r.interest)}</td>
            <td className="num text-right">{formatMoney(r.principal)}</td><td className="num text-right">{r.extra.minor === '0' ? '' : formatMoney(r.extra)}</td>
            <td className="num text-right">{formatMoney(r.balance)}</td></tr>))}</tbody>
      </table>
      {a.rows.length > 12 && <Button className="mt-2" size="sm" onClick={() => setAll(!all)}>{all ? 'Show first 12 payments' : `Show all ${a.rows.length} payments`}</Button>}
    </div>
  )
}

function Tile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return <Card className="p-3"><div className="text-xs text-muted">{label}</div><div className="num text-lg font-semibold">{value}</div>{sub && <div className="text-xs text-muted">{sub}</div>}</Card>
}

// ------------------------------------------------------------------ loans tab

function Loans() {
  const toast = useSession((s) => s.toast)
  const openQuickAdd = useSession((s) => s.openQuickAdd)
  const qc = useQueryClient()
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const liabilities = useMemo(() => (overview.data?.accounts ?? []).filter((a) => a.kind === 'liability' && !a.is_archived), [overview.data])
  const [accountId, setAccountId] = useState<number | null>(null)
  const [extra, setExtra] = useState('')
  const [editing, setEditing] = useState(false)
  const [removing, setRemoving] = useState(false)
  useEffect(() => { if (accountId === null && liabilities.length) setAccountId(liabilities[0]?.id ?? null) }, [liabilities, accountId])
  const account = liabilities.find((a) => a.id === accountId) ?? null
  const cur = account?.currency ?? 'USD'

  const terms = useQuery({ queryKey: ['loan-terms', accountId], queryFn: () => api.loanTerms(accountId as number), enabled: accountId !== null })
  const extraMoney = extra.trim() ? parseAmount(extra, cur) : null
  const proj = useQuery({
    queryKey: ['loan-proj', accountId, extra, terms.data?.annual_rate, terms.data?.term_months, terms.data?.scheduled_payment?.minor],
    queryFn: () => api.loanProject(accountId as number, today(), extraMoney),
    enabled: accountId !== null && !!terms.data && (extra.trim() === '' || extraMoney !== null),
    placeholderData: keepPreviousData,
  })
  const split = useQuery({ queryKey: ['loan-split', accountId, proj.data?.owed.minor], queryFn: () => api.loanNextPayment(accountId as number), enabled: !!terms.data && !!proj.data && proj.data.owed.minor !== '0', retry: false })
  const del = useMutation({
    mutationFn: () => api.loanTermsDelete(accountId as number),
    onSuccess: () => { toast('success', 'Loan terms removed (transactions are untouched)'); void qc.invalidateQueries({ queryKey: ['loan-terms'] }); void qc.invalidateQueries({ queryKey: ['debts'] }) },
    onError: (e: Error) => toast('error', e.message),
  })
  const p = proj.data

  return (
    <div className="space-y-4">
      {overview.isLoading ? <Spinner /> : liabilities.length === 0 ? (
        <Card className="p-4 text-sm text-muted">Add a loan, mortgage or credit-card account under Accounts to attach terms to it. You can still try numbers in the calculator below.</Card>
      ) : (
        <Card className="p-4">
          <div className="flex flex-wrap items-end gap-3">
            <Field label="Loan account"><Select value={accountId ?? ''} onChange={(e) => { setAccountId(Number(e.target.value)); setExtra('') }}>{liabilities.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
            {terms.data && <>
              <Button onClick={() => setEditing(true)}><Pencil size={14} /> Edit terms</Button>
              <Button variant="ghost" onClick={() => setRemoving(true)}><Trash2 size={14} /> Remove terms</Button>
            </>}
          </div>
          {terms.isLoading ? <div className="mt-3"><Spinner /></div> : !terms.data ? (
            <div className="mt-3"><p className="mb-2 text-sm text-muted">No terms saved for this account yet.</p><Button variant="primary" onClick={() => setEditing(true)}>Add loan terms</Button></div>
          ) : null}
        </Card>
      )}

      {terms.data && p && (
        <>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Tile label="Owed now (from your transactions)" value={formatMoney(p.owed)} />
            <Tile label="Regular payment" value={formatMoney(p.regular_payment)} sub={`${p.terms.annual_rate}% APR · ${p.terms.term_months}-month term`} />
            <Tile label="Next payment" value={p.next_payment_date} />
            <Tile label="Paid off" value={p.baseline.never_paid_off ? 'Never at this payment' : p.baseline.payoff_date ?? 'Already paid off'} sub={`${formatMoney(p.baseline.total_interest)} interest still to pay`} />
          </div>
          {p.baseline.never_paid_off && <p role="alert" className="text-sm text-danger">This payment does not pay the loan off within 100 years. Raise the payment or check the terms.</p>}
          {split.data && (
            <Card className="flex flex-wrap items-center gap-3 p-3 text-sm">
              <span>Next payment, estimated split: <b className="num">{formatMoney(split.data.principal)}</b> principal + <b className="num">{formatMoney(split.data.interest)}</b> interest. Confirm with your lender’s statement.</span>
              <Button size="sm" onClick={() => openQuickAdd(null, 'loan')}>Record a loan payment…</Button>
            </Card>
          )}
          <Card className="p-4">
            <Field label="What if I pay extra each month?" hint="Leave empty to use the extra amount saved with the terms.">
              <Input inputMode="decimal" className="max-w-40" placeholder="0.00" value={extra} onChange={(e) => setExtra(e.target.value)} />
            </Field>
            {extra.trim() !== '' && extraMoney === null && <p role="alert" className="mt-1 text-xs text-danger">Enter an amount like 100.00.</p>}
            {p.with_extra && p.interest_saved && (
              <p className="mt-3 text-sm" role="status">With the extra payment you finish <b>{p.months_saved} month{p.months_saved === 1 ? '' : 's'} sooner</b> ({p.with_extra.payoff_date}) and pay <b>{formatMoney(p.interest_saved)} less interest</b>.</p>
            )}
          </Card>
          <Card className="overflow-x-auto p-4">
            <h2 className="mb-2 font-medium">Remaining payments</h2>
            <ScheduleTable a={p.with_extra ?? p.baseline} label="Remaining payment schedule" />
          </Card>
        </>
      )}
      <ErrorNote error={proj.error} />
      {editing && accountId !== null && <TermsDialog account={account as Account} existing={terms.data ?? null} onClose={() => setEditing(false)}
        onSaved={() => { setEditing(false); void qc.invalidateQueries({ queryKey: ['loan-terms'] }); void qc.invalidateQueries({ queryKey: ['loan-proj'] }); void qc.invalidateQueries({ queryKey: ['debts'] }) }} />}
      <ConfirmDialog open={removing} danger busy={del.isPending} title="Remove these loan terms?" description="Your transactions are not affected; only the saved rate, term and payment are removed." confirmLabel="Remove terms" onCancel={() => setRemoving(false)} onConfirm={() => del.mutate(undefined, { onSuccess: () => setRemoving(false) })} />
      <Calculator_ />
    </div>
  )
}

function TermsDialog({ account, existing, onClose, onSaved }: { account: Account; existing: LoanTerms | null; onClose: () => void; onSaved: () => void }) {
  const cur = account.currency ?? 'USD'
  const [principal, setPrincipal] = useState(existing ? formatMoney(existing.original_principal, { code: false }).replace(/[^0-9.]/g, '') : '')
  const [rate, setRate] = useState(existing?.annual_rate ?? '')
  const [months, setMonths] = useState(String(existing?.term_months ?? 360))
  const [first, setFirst] = useState(existing?.first_payment_date ?? addMonths(today(), 1))
  const [payment, setPayment] = useState(existing?.scheduled_payment ? formatMoney(existing.scheduled_payment, { code: false }).replace(/[^0-9.]/g, '') : '')
  const [extra, setExtra] = useState(existing && existing.extra_monthly.minor !== '0' ? formatMoney(existing.extra_monthly, { code: false }).replace(/[^0-9.]/g, '') : '')
  const pm = principal ? parseAmount(principal, cur) : null
  const payM = payment.trim() ? parseAmount(payment, cur) : null
  const exM = extra.trim() ? parseAmount(extra, cur) : null
  const problem = !pm || BigInt(pm.minor) <= 0n ? 'Enter the original loan amount.' : !RATE_RE.test(rate) ? 'Enter the annual rate as a percentage, e.g. 6.25.' : !/^\d+$/.test(months) || Number(months) < 1 || Number(months) > 600 ? 'Term must be 1–600 months.' : payment.trim() && !payM ? 'Payment must be an amount like 1199.10.' : extra.trim() && !exM ? 'Extra must be an amount like 100.00.' : null
  const save = useMutation({
    mutationFn: () => api.loanTermsSet({ account_id: account.id, original_principal: pm as NonNullable<typeof pm>, annual_rate: rate, term_months: Number(months), scheduled_payment: payM, first_payment_date: first, extra_monthly: exM ?? { currency: cur, minor: '0' } }),
    onSuccess: onSaved,
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={`Loan terms: ${account.name}`} description="Leave the payment empty to use the standard level payment for these terms. Enter your lender’s payment if you know it.">
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label={`Original amount borrowed (${cur})`}><Input inputMode="decimal" value={principal} onChange={(e) => setPrincipal(e.target.value)} /></Field>
        <Field label="Annual interest rate (%)"><Input inputMode="decimal" value={rate} onChange={(e) => setRate(e.target.value)} /></Field>
        <Field label="Term (months)"><Input inputMode="numeric" value={months} onChange={(e) => setMonths(e.target.value)} /></Field>
        <Field label="First payment date"><Input type="date" value={first} onChange={(e) => setFirst(e.target.value)} /></Field>
        <Field label="Regular payment (optional)"><Input inputMode="decimal" value={payment} onChange={(e) => setPayment(e.target.value)} /></Field>
        <Field label="Extra paid each month (optional)"><Input inputMode="decimal" value={extra} onChange={(e) => setExtra(e.target.value)} /></Field>
      </div>
      {problem && <p className="mt-2 text-xs text-muted">{problem}</p>}
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!!problem || save.isPending} onClick={() => save.mutate()}>Save terms</Button></div>
    </Dialog>
  )
}

function Calculator_() {
  const [principal, setPrincipal] = useState('250000')
  const [rate, setRate] = useState('6.5')
  const [months, setMonths] = useState('360')
  const [extra, setExtra] = useState('')
  const [cur, setCur] = useState('USD')
  const workspace = useSession((s) => s.workspace)
  useEffect(() => { if (workspace?.reporting_currency) setCur(workspace.reporting_currency) }, [workspace])
  const pm = parseAmount(principal, cur)
  const ex = extra.trim() ? parseAmount(extra, cur) : null
  const valid = pm && BigInt(pm.minor) > 0n && RATE_RE.test(rate) && /^\d+$/.test(months) && Number(months) >= 1 && Number(months) <= 600 && (!extra.trim() || ex)
  const q = useQuery({
    queryKey: ['loan-quote', principal, rate, months, extra, cur],
    queryFn: () => api.loanQuote({ principal: pm as NonNullable<typeof pm>, annual_rate: rate, term_months: Number(months), payment: null, extra_monthly: ex, first_payment_date: addMonths(today(), 1) } satisfies QuoteRequest),
    enabled: !!valid,
  })
  return (
    <Card className="p-4">
      <h2 className="mb-1 flex items-center gap-2 font-medium"><Calculator size={16} /> Loan calculator</h2>
      <p className="mb-3 text-sm text-muted">Try a new loan or refinance. Nothing here is saved.</p>
      <div className="grid max-w-3xl gap-3 sm:grid-cols-4">
        <Field label="Amount"><Input inputMode="decimal" value={principal} onChange={(e) => setPrincipal(e.target.value)} /></Field>
        <Field label="Annual rate (%)"><Input inputMode="decimal" value={rate} onChange={(e) => setRate(e.target.value)} /></Field>
        <Field label="Term (months)"><Input inputMode="numeric" value={months} onChange={(e) => setMonths(e.target.value)} /></Field>
        <Field label="Extra per month"><Input inputMode="decimal" value={extra} onChange={(e) => setExtra(e.target.value)} /></Field>
      </div>
      <ErrorNote error={q.error} />
      {q.data && (
        <p className="mt-3 text-sm" role="status">
          Payment <b className="num">{formatMoney(q.data.regular_payment)}</b> a month · {q.data.months} payments, done {q.data.payoff_date} · total interest <b className="num">{formatMoney(q.data.total_interest)}</b> · total paid <b className="num">{formatMoney(q.data.total_paid)}</b>
        </p>
      )}
    </Card>
  )
}

// ------------------------------------------------------------------ payoff planner

interface Line { include: boolean; row: DebtRow; rate: string; min: string }

function Planner() {
  const workspace = useSession((s) => s.workspace)
  const debts = useQuery({ queryKey: ['debts'], queryFn: api.debtsOverview })
  const [cur, setCur] = useState<string | null>(null)
  const [lines, setLines] = useState<Line[]>([])
  const [budget, setBudget] = useState('')
  const [strategy, setStrategy] = useState<'avalanche' | 'snowball'>('avalanche')
  const currencies = useMemo(() => [...new Set((debts.data ?? []).map((d) => d.owed.currency))], [debts.data])
  useEffect(() => { if (!cur && currencies.length) setCur(currencies.includes(workspace?.reporting_currency ?? '') ? workspace?.reporting_currency ?? currencies[0] ?? null : currencies[0] ?? null) }, [currencies, cur, workspace])
  useEffect(() => {
    if (!debts.data || !cur) return
    setLines(debts.data.filter((d) => d.owed.currency === cur).map((row) => ({ include: true, row, rate: row.annual_rate ?? '', min: row.min_payment ? formatMoney(row.min_payment, { code: false }).replace(/[^0-9.]/g, '') : '' })))
    setBudget('')
  }, [debts.data, cur])

  const parsed = lines.map((l) => ({ ...l, minM: l.min.trim() === '' ? null : parseAmount(l.min, cur ?? 'USD'), rateOk: RATE_RE.test(l.rate) }))
  const chosen = parsed.filter((l) => l.include)
  const minSum = chosen.reduce((s, l) => s + (l.minM ? BigInt(l.minM.minor) : 0n), 0n)
  const budgetM = budget.trim() === '' ? (cur ? { currency: cur, minor: minSum.toString() } : null) : parseAmount(budget, cur ?? 'USD')
  const problem = chosen.length === 0 ? 'Tick at least one debt.' : chosen.some((l) => !l.rateOk) ? 'Every included debt needs an interest rate (0 is fine).' : chosen.some((l) => !l.minM) ? 'Every included debt needs a minimum payment.' : !budgetM ? 'Enter a monthly budget like 1500.00.' : BigInt(budgetM.minor) < minSum ? 'The budget is less than the minimum payments combined.' : null
  const req = problem || !cur || !budgetM ? null : {
    debts: chosen.map((l) => ({ name: l.row.name, account_id: l.row.account_id, balance: l.row.owed, annual_rate: l.rate, min_payment: l.minM as NonNullable<typeof l.minM> })),
    monthly_budget: budgetM, strategy: { kind: strategy } as DebtStrategy, start_date: today(),
  }
  const plan = useQuery({ queryKey: ['debt-plan', JSON.stringify(req)], queryFn: () => api.debtPlan(req as NonNullable<typeof req>), enabled: req !== null })
  const setLine = (i: number, p: Partial<Line>) => setLines(lines.map((l, j) => (j === i ? { ...l, ...p } : l)))

  if (debts.isLoading) return <Spinner />
  if ((debts.data ?? []).length === 0) return <Card className="p-4 text-sm text-muted">No debts to plan: no liability account currently has a balance owed.</Card>
  return (
    <div className="space-y-4">
      <Card className="overflow-x-auto p-4">
        {currencies.length > 1 && <div className="mb-3 max-w-48"><Field label="Currency (plans are per currency)"><Select value={cur ?? ''} onChange={(e) => setCur(e.target.value)}>{currencies.map((c) => <option key={c} value={c}>{c}</option>)}</Select></Field></div>}
        <table aria-label="Debts to include" className="w-full min-w-[40rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Include</th><th>Debt</th><th className="text-right">Owed</th><th>Rate (% APR)</th><th>Minimum payment</th></tr></thead>
          <tbody>{lines.map((l, i) => (
            <tr key={l.row.account_id} className="border-b border-border">
              <td className="p-1"><input type="checkbox" aria-label={`Include ${l.row.name}`} checked={l.include} onChange={(e) => setLine(i, { include: e.target.checked })} /></td>
              <td>{l.row.name} {!l.row.has_terms && <Badge tone="neutral">no loan terms</Badge>}</td>
              <td className="num text-right">{formatMoney(l.row.owed)}</td>
              <td><Input aria-label={`Rate for ${l.row.name}`} className="w-24" inputMode="decimal" value={l.rate} onChange={(e) => setLine(i, { rate: e.target.value })} /></td>
              <td><Input aria-label={`Minimum payment for ${l.row.name}`} className="w-32" inputMode="decimal" value={l.min} onChange={(e) => setLine(i, { min: e.target.value })} /></td>
            </tr>))}</tbody>
        </table>
        <div className="mt-3 flex flex-wrap items-end gap-3">
          <Field label="Total monthly budget for these debts" hint={`Minimums add up to ${cur ? formatMoney({ currency: cur, minor: minSum.toString() }) : ''}`}><Input aria-label="Total monthly budget" className="w-40" inputMode="decimal" placeholder={cur ? formatMoney({ currency: cur, minor: minSum.toString() }, { code: false }).replace(/[^0-9.]/g, '') : ''} value={budget} onChange={(e) => setBudget(e.target.value)} /></Field>
          <Field label="Extra money goes to"><Select value={strategy} onChange={(e) => setStrategy(e.target.value as 'avalanche' | 'snowball')}><option value="avalanche">Highest interest rate first (avalanche)</option><option value="snowball">Smallest balance first (snowball)</option></Select></Field>
        </div>
        {problem && <p className="mt-2 text-xs text-muted">{problem}</p>}
      </Card>
      <ErrorNote error={plan.error} />
      {plan.isFetching && <Spinner />}
      {plan.data && <PlanView c={plan.data} strategy={strategy} />}
    </div>
  )
}

function PlanView({ c, strategy }: { c: NonNullable<ReturnType<typeof useQuery<import('@/lib/types').PlanComparison>>['data']>; strategy: string }) {
  const cards: [string, PlanResult][] = [[strategy === 'avalanche' ? 'Avalanche (your choice)' : 'Snowball (your choice)', c.chosen], ['Avalanche', c.avalanche], ['Snowball', c.snowball], ['Minimum payments only', c.minimum_only]]
  const saved = BigInt(c.minimum_only.total_interest.minor) - BigInt(c.chosen.total_interest.minor)
  const [all, setAll] = useState(false)
  const t = all ? c.chosen.timeline : c.chosen.timeline.slice(0, 12)
  return (
    <div className="space-y-4">
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4" role="group" aria-label="Strategy comparison">
        {cards.map(([label, r], i) => (
          <Card key={label} className={`p-3 ${i === 0 ? 'border-accent' : ''}`}>
            <div className="text-xs text-muted">{label}</div>
            <div className="text-lg font-semibold">{r.never ? 'Never (100+ years)' : r.debt_free_date}</div>
            <div className="text-sm text-muted">{r.never ? 'Payments do not cover interest' : `${r.months} months`}</div>
            <div className="num text-sm">Interest {formatMoney(r.total_interest)}</div>
          </Card>
        ))}
      </div>
      {!c.chosen.never && !c.minimum_only.never && saved > 0n && <p className="text-sm" role="status">Paying this budget instead of only the minimums saves <b className="num">{formatMoney({ currency: c.chosen.total_interest.currency, minor: saved.toString() })}</b> in interest and {c.minimum_only.months - c.chosen.months} months.</p>}
      <Card className="p-4">
        <h2 className="mb-2 font-medium">Payoff order</h2>
        <ol className="list-decimal pl-5 text-sm">{c.chosen.payoffs.map((p) => <li key={p.name}>{p.name}: month {p.month} ({p.date}), interest paid {formatMoney(p.interest_paid)}</li>)}</ol>
      </Card>
      <Card className="overflow-x-auto p-4">
        <h2 className="mb-2 font-medium">Month by month</h2>
        <table aria-label="Payoff timeline" className="w-full min-w-[32rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Month</th><th>Date</th><th className="text-right">Paid</th><th className="text-right">Interest</th><th className="text-right">Total owed after</th></tr></thead>
          <tbody>{t.map((m) => <tr key={m.month} className="border-b border-border"><td className="p-1">{m.month}</td><td>{m.date}</td><td className="num text-right">{formatMoney(m.paid)}</td><td className="num text-right">{formatMoney(m.interest)}</td><td className="num text-right">{formatMoney(m.balance_after)}</td></tr>)}</tbody>
        </table>
        {c.chosen.timeline.length > 12 && <Button className="mt-2" size="sm" onClick={() => setAll(!all)}>{all ? 'Show first 12 months' : `Show all ${c.chosen.timeline.length} months`}</Button>}
      </Card>
    </div>
  )
}
