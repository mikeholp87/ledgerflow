import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, ArrowLeft, ArrowRight, CheckCircle2, Copy, Lightbulb, Plus, Settings2, ArrowLeftRight } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, minorToDecimal, parseAmount } from '@/lib/money'
import { currentYm, today, ymAdd, ymLabel, isValidIsoDate } from '@/lib/dates'
import type { Budget as B, Method, NewBudget, PlannerRow, Suggestion } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

export const METHOD_LABEL: Record<Method, string> = {
  category: 'Category budget', zero_based: 'Zero-based', envelope: 'Envelope', percentage: 'Percentage-based',
  fifty_thirty_twenty: '50/30/20', custom: 'Custom spending plan',
}
const METHOD_HELP: Record<Method, string> = {
  category: 'Set a limit per category and compare with actual spending.',
  zero_based: 'Give every unit of planned income a job: planned income minus planned spending should be zero.',
  envelope: 'Assign money you actually have to categories. You cannot assign more than is available.',
  percentage: 'Plan each category as a percentage of income.',
  fifty_thirty_twenty: 'Needs 50% · wants 30% · savings 20% of income. Place categories in buckets.',
  custom: 'A freely planned spending plan over a monthly, annual or custom date range.',
}
const STATUS: Record<string, { label: string; tone: 'good' | 'warn' | 'bad' | 'neutral'; icon: string }> = {
  ok: { label: 'On track', tone: 'good', icon: '✓' }, warning: { label: 'Near limit', tone: 'warn', icon: '!' },
  over: { label: 'Over', tone: 'bad', icon: '▲' }, unbudgeted: { label: 'Unbudgeted', tone: 'warn', icon: '?' },
}

export function Budget() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const budgets = useQuery({ queryKey: ['budgets'], queryFn: () => api.budgets(false) })
  const [id, setId] = useState<number | null>(null)
  const [ym, setYm] = useState(currentYm())
  const [creating, setCreating] = useState(false)
  const [editing, setEditing] = useState(false)
  const [dialog, setDialog] = useState<'suggest' | 'transfer' | null>(null)
  const list = useMemo(() => budgets.data ?? [], [budgets.data])
  const current: B | undefined = list.find((b) => b.id === id) ?? list[0]
  useEffect(() => { if (!id && list[0]) setId(list[0].id) }, [id, list])
  const key = current?.period_kind === 'annual' ? ym.slice(0, 4) : current?.period_kind === 'custom' ? 'custom' : ym
  const planner = useQuery({ queryKey: ['planner', current?.id, key], enabled: !!current, queryFn: () => api.planner(current!.id, key, today()) })
  const p = planner.data

  const copy = useMutation({
    mutationFn: () => api.copyPeriod(current!.id, current!.period_kind === 'annual' ? String(Number(key) - 1) : ymAdd(key, -1), key, false, today()),
    onSuccess: (n) => { toast(n ? 'success' : 'info', n ? `Copied ${n} planned amounts from the previous period.` : 'Nothing to copy (already planned or previous period is empty).'); void qc.invalidateQueries({ queryKey: ['planner'] }) },
    onError: (e: Error) => toast('error', e.message),
  })

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-4 flex flex-wrap items-center gap-3">
        <h1 className="text-xl font-semibold">Budget Planner</h1>
        {list.length > 0 && (
          <Select aria-label="Budget" className="w-60" value={current?.id ?? ''} onChange={(e) => setId(Number(e.target.value))}>
            {list.map((b) => <option key={b.id} value={b.id}>{b.name}</option>)}
          </Select>
        )}
        {current && current.period_kind !== 'custom' && (
          <div className="flex items-center gap-1" role="group" aria-label="Period">
            <Button size="icon" variant="ghost" aria-label="Previous period" onClick={() => setYm(ymAdd(ym, current.period_kind === 'annual' ? -12 : -1))}><ArrowLeft size={16} /></Button>
            <span className="min-w-36 text-center font-medium">{current.period_kind === 'annual' ? key : ymLabel(key)}</span>
            <Button size="icon" variant="ghost" aria-label="Next period" onClick={() => setYm(ymAdd(ym, current.period_kind === 'annual' ? 12 : 1))}><ArrowRight size={16} /></Button>
            <Button size="sm" variant="ghost" onClick={() => setYm(currentYm())}>Today</Button>
          </div>
        )}
        {current?.period_kind === 'custom' && <span className="text-sm text-muted">{current.custom_start} → {current.custom_end}</span>}
        <div className="flex-1" />
        {current && <Button onClick={() => setEditing(true)}><Settings2 size={14} /> Settings</Button>}
        <Button variant="primary" onClick={() => setCreating(true)}><Plus size={16} /> New budget</Button>
      </div>

      {budgets.isLoading && <Spinner />}
      {!budgets.isLoading && list.length === 0 && (
        <Card className="mx-auto mt-10 max-w-xl p-8 text-center">
          <h2 className="mb-2 text-lg font-semibold">Plan your spending</h2>
          <p className="mb-4 text-sm text-muted">Create a budget to compare what you plan with what you actually spend. Budgets never change your transactions.</p>
          <Button variant="primary" onClick={() => setCreating(true)}>Create your first budget</Button>
        </Card>
      )}
      <ErrorNote error={planner.error} />

      {current && p && (
        <>
          <p className="mb-3 text-sm text-muted">{METHOD_LABEL[current.method]} — {METHOD_HELP[current.method]} {current.scope !== 'all' && <Badge tone="info">{current.scope} only</Badge>} {current.rollover_mode !== 'none' && current.period_kind === 'monthly' && <Badge tone="info">rollover: {current.rollover_mode === 'unused' ? 'unused money' : 'all (incl. overspending)'}</Badge>}</p>
          {p.missing_rates.length > 0 && <p className="mb-3 flex items-center gap-2 rounded-md bg-warnsoft px-3 py-2 text-sm text-warn"><AlertTriangle size={16} /> No exchange rate for {p.missing_rates.join(', ')}; that spending is excluded from actuals.</p>}
          <MethodSummary p={p} />
          <div className="mb-3 flex flex-wrap gap-2">
            {current.period_kind !== 'custom' && <Button onClick={() => copy.mutate()}><Copy size={14} /> Copy previous period</Button>}
            {current.period_kind === 'monthly' && <Button onClick={() => setDialog('suggest')}><Lightbulb size={14} /> Suggest from history</Button>}
            <Button onClick={() => setDialog('transfer')}><ArrowLeftRight size={14} /> Move between categories</Button>
          </div>
          <PlannerTable b={current} rows={p.rows} periodKey={key} />
          <AddRow b={current} rows={p.rows} periodKey={key} />
          <Suggest open={dialog === 'suggest'} onClose={() => setDialog(null)} b={current} periodKey={key} />
          <Transfer open={dialog === 'transfer'} onClose={() => setDialog(null)} b={current} periodKey={key} rows={p.rows} />
        </>
      )}
      <CreateBudget open={creating} onClose={() => setCreating(false)} onCreated={(nid) => setId(nid)} />
      {current && <EditBudget open={editing} onClose={() => setEditing(false)} b={current} />}
    </div>
  )
}

function Tile({ label, value, tone, hint }: { label: string; value: string; tone?: 'bad' | 'good'; hint?: string }) {
  return <div className="rounded-md border border-border bg-panel p-3"><div className="text-xs text-muted">{label}</div><div className={`num text-xl font-semibold ${tone === 'bad' ? 'text-danger' : tone === 'good' ? 'text-accent' : ''}`}>{value}</div>{hint && <div className="text-xs text-muted">{hint}</div>}</div>
}

function MethodSummary({ p }: { p: import('@/lib/types').Planner }) {
  const t = p.totals
  const util = BigInt(t.planned_expenses.minor) > 0n ? Number((BigInt(t.actual_expenses.minor) * 1000n) / BigInt(t.planned_expenses.minor)) / 10 : null
  return (
    <div className="mb-4 grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
      <Tile label="Planned spending" value={formatMoney(t.planned_expenses)} />
      <Tile label="Actual spending" value={formatMoney(t.actual_expenses)} hint={util !== null ? `${util}% of plan` : undefined} />
      <Tile label="Planned income" value={formatMoney(t.planned_income)} />
      <Tile label="Actual income" value={formatMoney(t.actual_income)} />
      {p.zero_based && <Tile label="Unallocated (planned income − planned spending)" value={`${p.zero_based.balanced ? '✓ ' : ''}${formatMoney(p.zero_based.unallocated)}`} tone={p.zero_based.balanced ? 'good' : BigInt(p.zero_based.unallocated.minor) < 0n ? 'bad' : undefined} hint={p.zero_based.balanced ? 'Every unit has a job' : BigInt(p.zero_based.unallocated.minor) < 0n ? 'Planning more than planned income' : 'Still to assign'} />}
      {p.envelope && <>
        <Tile label="Available to assign" value={formatMoney(p.envelope.unassigned)} tone={BigInt(p.envelope.unassigned.minor) < 0n ? 'bad' : 'good'} hint="cash you hold minus money in envelopes" />
        <Tile label="In envelopes" value={formatMoney(p.envelope.assigned_total)} hint={p.envelope.overspent_envelopes ? `${p.envelope.overspent_envelopes} overspent` : undefined} />
        <Tile label="Budgetable cash" value={formatMoney(p.envelope.budgetable_cash)} hint="on-budget cash minus card debt" />
      </>}
      {p.buckets && p.buckets.map((b) => (
        <Tile key={b.bucket} label={`${b.bucket[0]?.toUpperCase()}${b.bucket.slice(1)} · target ${b.target_pct}%`} value={`${formatMoney(b.actual)}`} hint={`target ${formatMoney(b.target)} · actual ${b.actual_pct ?? '—'}%`} tone={b.bucket === 'savings' ? (BigInt(b.actual.minor) >= BigInt(b.target.minor) ? 'good' : undefined) : BigInt(b.actual.minor) > BigInt(b.target.minor) ? 'bad' : undefined} />
      ))}
      {p.unbucketed_spending && BigInt(p.unbucketed_spending.minor) > 0n && <Tile label="Not in a bucket" value={formatMoney(p.unbucketed_spending)} hint="assign these categories to needs or wants" />}
      {p.budget.method === 'percentage' && <Tile label="Income used as the base" value={formatMoney(p.base_income)} hint="planned income if set, otherwise actual" />}
    </div>
  )
}

function Cellmoney({ m, danger }: { m: import('@/lib/types').Money; danger?: boolean }) {
  return <span className={`num ${danger ? 'text-danger' : ''}`}>{formatMoney(m)}</span>
}

function PlannedInput({ b, row, periodKey }: { b: B; row: PlannerRow; periodKey: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const exp = exponentOf(b.currency)
  const shown = minorToDecimal(row.planned.minor, exp)
  const [v, setV] = useState(shown)
  useEffect(() => { setV(shown) }, [shown])
  const m = useMutation({
    mutationFn: (planned: import('@/lib/types').Money) => api.setAllocation(b.id, row.category_id, periodKey, planned, b.method === 'percentage' ? row.percent : null, today()),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ['planner'] }),
    onError: (e: Error) => { toast('error', e.message); setV(shown) },
  })
  const commit = () => {
    if (v === shown) return
    const parsed = parseAmount(v, b.currency)
    if (!parsed || parsed.minor.startsWith('-')) { toast('error', 'Enter a valid, non-negative amount.'); setV(shown); return }
    m.mutate(parsed)
  }
  return <Input aria-label={`Planned for ${row.name}`} inputMode="decimal" className="num h-8 w-28 text-right" value={v} onChange={(e) => setV(e.target.value)} onBlur={commit} onKeyDown={(e) => { if (e.key === 'Enter') (e.target as HTMLInputElement).blur() }} />
}

function PercentInput({ b, row, periodKey }: { b: B; row: PlannerRow; periodKey: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const [v, setV] = useState(row.percent ?? '')
  useEffect(() => { setV(row.percent ?? '') }, [row.percent])
  const m = useMutation({
    mutationFn: (pct: string) => api.setAllocation(b.id, row.category_id, periodKey, { currency: b.currency, minor: '0' }, pct, today()),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ['planner'] }),
    onError: (e: Error) => { toast('error', e.message); setV(row.percent ?? '') },
  })
  return <Input aria-label={`Percent for ${row.name}`} inputMode="decimal" className="num h-8 w-20 text-right" placeholder="%" value={v} onChange={(e) => setV(e.target.value)} onBlur={() => { if (v !== (row.percent ?? '') && /^\d+(\.\d+)?$/.test(v)) m.mutate(v) }} />
}

function PlannerTable({ b, rows, periodKey }: { b: B; rows: PlannerRow[]; periodKey: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const setBucket = useMutation({ mutationFn: (a: { id: number; bucket: string | null }) => api.setBucket(a.id, a.bucket), onSuccess: () => void qc.invalidateQueries({ queryKey: ['planner'] }), onError: (e: Error) => toast('error', e.message) })
  const pct = b.method === 'percentage', bucket = b.method === 'fifty_thirty_twenty'
  const groups = [['Income', rows.filter((r) => r.kind === 'income')], ['Spending', rows.filter((r) => r.kind === 'expense')]] as const
  return (
    <div className="overflow-x-auto rounded-lg border border-border bg-panel">
      <table className="w-full text-sm">
        <caption className="sr-only">Budget planner for {periodKey}</caption>
        <thead className="bg-panel2 text-xs text-muted">
          <tr className="text-right">
            <th className="px-3 py-2 text-left">Category</th><th className="px-2">Planned</th>{pct && <th className="px-2">% of income</th>}<th className="px-2">Actual</th>
            <th className="px-2">Rollover</th><th className="px-2">Remaining</th><th className="px-2">Forecast</th><th className="px-2">Used</th>{bucket && <th className="px-2 text-left">Bucket</th>}<th className="px-2 text-left">Status</th><th className="px-2">Last year</th>
          </tr>
        </thead>
        {groups.map(([title, list]) => (
          <tbody key={title}>
            <tr><th colSpan={11} className="bg-panel2/50 px-3 py-1.5 text-left text-xs font-semibold uppercase tracking-wide text-muted">{title}</th></tr>
            {list.length === 0 && <tr><td colSpan={11} className="px-3 py-3 text-muted">None yet. Use “Add category” below.</td></tr>}
            {list.map((r) => {
              const st = STATUS[r.status] ?? STATUS.ok!
              const used = r.pct_used ? Math.min(100, Number(r.pct_used)) : 0
              return (
                <tr key={r.category_id} className="border-t border-border text-right">
                  <td className="px-3 py-1.5 text-left">{r.name}</td>
                  <td className="px-2"><PlannedInput b={b} row={r} periodKey={periodKey} /></td>
                  {pct && <td className="px-2">{r.kind === 'expense' ? <PercentInput b={b} row={r} periodKey={periodKey} /> : null}</td>}
                  <td className="px-2"><Cellmoney m={r.actual} /></td>
                  <td className="px-2"><Cellmoney m={r.carried_in} danger={BigInt(r.carried_in.minor) < 0n} /></td>
                  <td className="px-2"><Cellmoney m={r.remaining} danger={BigInt(r.remaining.minor) < 0n && r.kind === 'expense'} /></td>
                  <td className="px-2"><Cellmoney m={r.forecast} danger={r.kind === 'expense' && BigInt(r.forecast.minor) > BigInt(r.planned.minor) + BigInt(r.carried_in.minor) && BigInt(r.planned.minor) > 0n} /></td>
                  <td className="px-2"><div className="flex items-center justify-end gap-2"><span className="num w-12">{r.pct_used ? `${r.pct_used}%` : '—'}</span><span className="h-1.5 w-14 overflow-hidden rounded bg-panel2" aria-hidden><span className={`block h-full ${r.status === 'over' ? 'bg-danger' : r.status === 'warning' ? 'bg-warn' : 'bg-accent'}`} style={{ width: `${used}%` }} /></span></div></td>
                  {bucket && <td className="px-2 text-left">{r.kind === 'expense' && <Select aria-label={`Bucket for ${r.name}`} className="h-8 w-28" value={r.bucket ?? ''} onChange={(e) => setBucket.mutate({ id: r.category_id, bucket: e.target.value || null })}><option value="">—</option><option value="needs">Needs</option><option value="wants">Wants</option><option value="savings">Savings</option></Select>}</td>}
                  <td className="px-2 text-left"><Badge tone={st.tone}>{st.icon} {st.label}</Badge></td>
                  <td className="num px-2 text-muted">{r.prior_year_actual ? formatMoney(r.prior_year_actual) : '—'}</td>
                </tr>
              )
            })}
          </tbody>
        ))}
      </table>
    </div>
  )
}

function AddRow({ b, rows, periodKey }: { b: B; rows: PlannerRow[]; periodKey: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const [pick, setPick] = useState('')
  const used = new Set(rows.map((r) => r.category_id))
  const options = (cats.data ?? []).filter((c) => !used.has(c.id) && c.include_in_budget && c.kind !== 'equity')
  const add = useMutation({
    mutationFn: () => api.setAllocation(b.id, Number(pick), periodKey, { currency: b.currency, minor: '0' }, null, today()),
    onSuccess: () => { setPick(''); void qc.invalidateQueries({ queryKey: ['planner'] }) },
    onError: (e: Error) => toast('error', e.message),
  })
  return (
    <div className="mt-3 flex items-center gap-2">
      <Select aria-label="Add category" className="w-64" value={pick} onChange={(e) => setPick(e.target.value)}>
        <option value="">Add a category…</option>
        {options.map((c) => <option key={c.id} value={c.id}>{c.name} ({c.kind})</option>)}
      </Select>
      <Button disabled={!pick || add.isPending} onClick={() => add.mutate()}><Plus size={14} /> Add</Button>
    </div>
  )
}

function Suggest({ open, onClose, b, periodKey }: { open: boolean; onClose: () => void; b: B; periodKey: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const [lookback, setLookback] = useState(3)
  const q = useQuery({ queryKey: ['suggest', b.id, periodKey, lookback], enabled: open, queryFn: () => api.suggest(b.id, periodKey, lookback) })
  const [chosen, setChosen] = useState<Record<number, boolean>>({})
  useEffect(() => { setChosen(Object.fromEntries((q.data ?? []).map((s) => [s.category_id, true]))) }, [q.data])
  const apply = useMutation({
    mutationFn: async (items: Suggestion[]) => { for (const s of items) await api.setAllocation(b.id, s.category_id, periodKey, s.suggested, null, today()) },
    onSuccess: () => { toast('success', 'Suggested amounts applied.'); void qc.invalidateQueries({ queryKey: ['planner'] }); onClose() },
    onError: (e: Error) => toast('error', e.message),
  })
  const items = (q.data ?? []).filter((s) => chosen[s.category_id])
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Suggestions from your history" description="Average monthly spending over recent months, rounded to whole units. Nothing is applied until you confirm." wide>
      <div className="mb-3 flex items-center gap-2 text-sm"><label htmlFor="lb">Look back</label><Select id="lb" className="w-28" value={lookback} onChange={(e) => setLookback(Number(e.target.value))}>{[1, 3, 6, 12].map((n) => <option key={n} value={n}>{n} month{n > 1 ? 's' : ''}</option>)}</Select></div>
      {q.isLoading ? <Spinner /> : (q.data ?? []).length === 0 ? <p className="text-sm text-muted">No spending history found for that period.</p> : (
        <table className="w-full text-sm"><thead className="text-left text-xs text-muted"><tr><th className="w-8" /><th>Category</th><th className="text-right">Currently planned</th><th className="text-right">Suggested</th></tr></thead>
          <tbody>{(q.data ?? []).map((s) => (
            <tr key={s.category_id} className="border-t border-border"><td><input type="checkbox" aria-label={`Apply ${s.name}`} checked={!!chosen[s.category_id]} onChange={(e) => setChosen({ ...chosen, [s.category_id]: e.target.checked })} /></td><td className="py-1.5">{s.name}</td><td className="num text-right">{formatMoney(s.current)}</td><td className="num text-right font-medium">{formatMoney(s.suggested)}</td></tr>
          ))}</tbody></table>
      )}
      <div className="mt-4 flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!items.length || apply.isPending} onClick={() => apply.mutate(items)}>Apply {items.length} suggestion{items.length === 1 ? '' : 's'}</Button></div>
    </Dialog>
  )
}

function Transfer({ open, onClose, b, periodKey, rows }: { open: boolean; onClose: () => void; b: B; periodKey: string; rows: PlannerRow[] }) {
  const qc = useQueryClient()
  const toast = useSession((s) => s.toast)
  const [from, setFrom] = useState(''); const [to, setTo] = useState(''); const [amt, setAmt] = useState('')
  const kindOf = rows.find((r) => String(r.category_id) === from)?.kind
  const amount = parseAmount(amt, b.currency)
  const m = useMutation({
    mutationFn: () => api.budgetTransfer(b.id, periodKey, Number(from), Number(to), amount as import('@/lib/types').Money),
    onSuccess: () => { toast('success', 'Planned money moved.'); void qc.invalidateQueries({ queryKey: ['planner'] }); setAmt(''); onClose() },
  })
  const valid = from && to && from !== to && amount && !amount.minor.startsWith('-') && amount.minor !== '0'
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Move planned money" description="Moves part of one category's plan to another. The total stays the same and no transactions are created.">
      <div className="space-y-3">
        <Field label="From"><Select value={from} onChange={(e) => { setFrom(e.target.value); setTo('') }}><option value="">Select…</option>{rows.filter((r) => BigInt(r.planned.minor) > 0n).map((r) => <option key={r.category_id} value={r.category_id}>{r.name} ({formatMoney(r.planned)} planned)</option>)}</Select></Field>
        <Field label="To"><Select value={to} onChange={(e) => setTo(e.target.value)}><option value="">Select…</option>{rows.filter((r) => String(r.category_id) !== from && r.kind === kindOf).map((r) => <option key={r.category_id} value={r.category_id}>{r.name}</option>)}</Select></Field>
        <Field label={`Amount (${b.currency})`} error={amt && !amount ? 'Enter a valid amount' : null}><Input inputMode="decimal" className="num text-right" value={amt} onChange={(e) => setAmt(e.target.value)} /></Field>
        <ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!valid || m.isPending} onClick={() => m.mutate()}>Move</Button></div>
      </div>
    </Dialog>
  )
}

function CreateBudget({ open, onClose, onCreated }: { open: boolean; onClose: () => void; onCreated: (id: number) => void }) {
  const ws = useSession((s) => s.workspace)
  const qc = useQueryClient()
  const toast = useSession((s) => s.toast)
  const [name, setName] = useState(''); const [method, setMethod] = useState<Method>((ws?.budgeting_method as Method) ?? 'category')
  const [scope, setScope] = useState('all'); const [kind, setKind] = useState('monthly'); const [roll, setRoll] = useState('none')
  const [start, setStart] = useState(currentYm()); const [cs, setCs] = useState(today()); const [ce, setCe] = useState(today())
  const m = useMutation({
    mutationFn: () => api.budgetCreate({ name, method, scope, period_kind: kind, custom_start: kind === 'custom' ? cs : null, custom_end: kind === 'custom' ? ce : null, currency: ws?.reporting_currency ?? 'USD', rollover_mode: roll, start_period: start } satisfies NewBudget),
    onSuccess: (id) => { toast('success', 'Budget created.'); void qc.invalidateQueries({ queryKey: ['budgets'] }); onCreated(id); setName(''); onClose() },
  })
  const bad = !name.trim() || (kind === 'custom' && (!isValidIsoDate(cs) || !isValidIsoDate(ce) || cs > ce)) || !/^\d{4}-\d{2}$/.test(start)
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="New budget" description="Budgets are plans, not transactions. You can change the method later without touching your ledger." wide>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Name" className="sm:col-span-2"><Input value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Household, Business" autoFocus /></Field>
        <Field label="Method" hint={METHOD_HELP[method]} className="sm:col-span-2"><Select value={method} onChange={(e) => setMethod(e.target.value as Method)}>{(Object.keys(METHOD_LABEL) as Method[]).map((k) => <option key={k} value={k}>{METHOD_LABEL[k]}</option>)}</Select></Field>
        <Field label="Covers" hint="Which transactions count toward actuals."><Select value={scope} onChange={(e) => setScope(e.target.value)}><option value="all">All transactions (household)</option><option value="personal">Personal only</option><option value="business">Business only</option></Select></Field>
        <Field label="Period"><Select value={kind} onChange={(e) => setKind(e.target.value)}><option value="monthly">Monthly</option><option value="annual">Annual</option><option value="custom">Custom date range</option></Select></Field>
        {kind === 'custom' && <><Field label="From"><Input type="date" value={cs} onChange={(e) => setCs(e.target.value)} /></Field><Field label="To"><Input type="date" value={ce} onChange={(e) => setCe(e.target.value)} /></Field></>}
        {kind === 'monthly' && <>
          <Field label="Rollover" hint="What happens to leftover money."><Select value={roll} onChange={(e) => setRoll(e.target.value)}><option value="none">None (each month stands alone)</option><option value="unused">Carry unused money forward</option><option value="all">Carry everything (overspending too)</option></Select></Field>
          <Field label="Budgeting starts" hint="Rollover and envelopes count from this month."><Input type="month" value={start} onChange={(e) => setStart(e.target.value)} /></Field>
        </>}
      </div>
      <ErrorNote error={m.error} />
      <div className="mt-4 flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={bad || m.isPending} onClick={() => m.mutate()}>Create budget</Button></div>
    </Dialog>
  )
}

function EditBudget({ open, onClose, b }: { open: boolean; onClose: () => void; b: B }) {
  const qc = useQueryClient()
  const toast = useSession((s) => s.toast)
  const [name, setName] = useState(b.name); const [method, setMethod] = useState<Method>(b.method)
  const [scope, setScope] = useState(b.scope); const [roll, setRoll] = useState(b.rollover_mode)
  useEffect(() => { setName(b.name); setMethod(b.method); setScope(b.scope); setRoll(b.rollover_mode) }, [b, open])
  const m = useMutation({
    mutationFn: (archived?: boolean) => api.budgetUpdate(b.id, { name, method, scope, rollover_mode: roll, is_archived: archived }),
    onSuccess: () => { toast('success', 'Budget updated. Your transactions were not changed.'); void qc.invalidateQueries(); onClose() },
  })
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Budget settings" description="Changing the method re-interprets the same plan; it never alters your ledger.">
      <div className="space-y-3">
        <Field label="Name"><Input value={name} onChange={(e) => setName(e.target.value)} /></Field>
        <Field label="Method" hint={METHOD_HELP[method]}><Select value={method} onChange={(e) => setMethod(e.target.value as Method)}>{(Object.keys(METHOD_LABEL) as Method[]).map((k) => <option key={k} value={k}>{METHOD_LABEL[k]}</option>)}</Select></Field>
        <Field label="Covers"><Select value={scope} onChange={(e) => setScope(e.target.value as B['scope'])}><option value="all">All transactions</option><option value="personal">Personal only</option><option value="business">Business only</option></Select></Field>
        {b.period_kind === 'monthly' && <Field label="Rollover"><Select value={roll} onChange={(e) => setRoll(e.target.value as B['rollover_mode'])}><option value="none">None</option><option value="unused">Carry unused money</option><option value="all">Carry everything</option></Select></Field>}
        <ErrorNote error={m.error} />
        <div className="flex justify-between"><Button variant="danger" onClick={() => m.mutate(true)}>Archive budget</Button><div className="flex gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={m.isPending} onClick={() => m.mutate(undefined)}><CheckCircle2 size={14} /> Save</Button></div></div>
      </div>
    </Dialog>
  )
}

