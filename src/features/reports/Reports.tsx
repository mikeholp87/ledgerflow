import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, Download, FileText, Play, Printer, Save, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney } from '@/lib/money'
import { RANGE_LABELS, rangeFor, type RangeKey, isValidIsoDate, currentYm } from '@/lib/dates'
import type { Cell, Drill, DrillRow, Report, ReportFilters, ReportRequest } from '@/lib/types'
import { Badge, Button, Card, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'
import { Chart, chartColors } from '@/components/Chart'
import { toNumber } from '@/lib/money'

const emptyFilters = (): ReportFilters => ({ accounts: [], categories: [], payees: [], tags: [], classification: null, status: null })

function CellView({ c }: { c: Cell }) {
  switch (c.t) {
    case 'text': return <>{c.v}</>
    case 'money': return <span className="num">{formatMoney(c.v)}</span>
    case 'pct': return <span className="num">{c.v}%</span>
    case 'int': return <span className="num">{c.v}</span>
    default: return null
  }
}

function MultiPick({ label, options, value, onChange }: { label: string; options: { id: number; name: string }[]; value: number[]; onChange: (v: number[]) => void }) {
  return (
    <details className="relative">
      <summary className="flex h-9 cursor-pointer items-center justify-between rounded-md border border-border bg-panel px-3 text-sm">{label}{value.length ? ` (${value.length})` : ': all'}</summary>
      <div className="absolute z-20 mt-1 max-h-60 w-64 overflow-y-auto rounded-md border border-border bg-panel p-2 shadow-lg">
        {value.length > 0 && <button type="button" className="mb-1 text-xs underline" onClick={() => onChange([])}>Clear</button>}
        {options.map((o) => <label key={o.id} className="flex items-center gap-2 py-0.5 text-sm"><input type="checkbox" checked={value.includes(o.id)} onChange={(e) => onChange(e.target.checked ? [...value, o.id] : value.filter((x) => x !== o.id))} /> {o.name}</label>)}
      </div>
    </details>
  )
}

export function Reports() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const kinds = useQuery({ queryKey: ['report-kinds'], queryFn: api.reportKinds })
  const accounts = useQuery({ queryKey: ['accounts', true], queryFn: () => api.accountsOverview(true) })
  const cats = useQuery({ queryKey: ['categories', true], queryFn: () => api.categories(true) })
  const budgets = useQuery({ queryKey: ['budgets'], queryFn: () => api.budgets(false) })
  const saved = useQuery({ queryKey: ['saved-reports'], queryFn: api.reportSaved })
  const [kind, setKind] = useState('income_expense')
  const [range, setRange] = useState<RangeKey>('last_3'); const init = rangeFor('last_3')
  const [from, setFrom] = useState(init.from); const [to, setTo] = useState(init.to)
  const [filters, setFilters] = useState<ReportFilters>(emptyFilters())
  const [tags, setTags] = useState('')
  const [budgetId, setBudgetId] = useState(''); const [period, setPeriod] = useState(currentYm())
  const [drillRow, setDrillRow] = useState<{ label: string; drill: Drill } | null>(null)
  const [saveName, setSaveName] = useState('')
  useEffect(() => { if (!budgetId && budgets.data?.[0]) setBudgetId(String(budgets.data[0].id)) }, [budgets.data, budgetId])

  const request: ReportRequest = useMemo(() => ({
    kind, from, to, filters: { ...filters, tags: tags.split(',').map((t) => t.trim()).filter(Boolean) },
    budget_id: kind === 'budget_vs_actual' && budgetId ? Number(budgetId) : null, period_key: kind === 'budget_vs_actual' ? period : null,
  }), [kind, from, to, filters, tags, budgetId, period])
  const [submitted, setSubmitted] = useState<ReportRequest | null>(null)
  const run = useQuery({ queryKey: ['report', submitted], enabled: !!submitted, queryFn: () => api.reportRun(submitted!) })
  const rep: Report | undefined = run.data
  const drill = useQuery({ queryKey: ['drill', submitted, drillRow?.drill], enabled: !!submitted && !!drillRow, queryFn: () => api.reportDrill(submitted!, drillRow!.drill) })
  const exp = useMutation({ mutationFn: (f: 'csv' | 'html' | 'xlsx') => api.reportExport(request, f), onSuccess: (p) => { if (p) toast('success', `Saved ${p}`) }, onError: (e: Error) => toast('error', e.message) })
  const save = useMutation({ mutationFn: () => api.reportSave(saveName, request), onSuccess: () => { toast('success', 'Report configuration saved.'); setSaveName(''); void qc.invalidateQueries({ queryKey: ['saved-reports'] }) }, onError: (e: Error) => toast('error', e.message) })
  const del = useMutation({ mutationFn: (id: number) => api.reportSavedDelete(id), onSuccess: () => void qc.invalidateQueries({ queryKey: ['saved-reports'] }) })
  const loadSaved = (r: ReportRequest) => { setKind(r.kind); setFrom(r.from); setTo(r.to); setRange('custom'); setFilters({ ...emptyFilters(), ...r.filters, tags: [] }); setTags(r.filters.tags.join(', ')); if (r.budget_id) setBudgetId(String(r.budget_id)); if (r.period_key) setPeriod(r.period_key); setSubmitted(r); setDrillRow(null) }
  const badRange = !isValidIsoDate(from) || !isValidIsoDate(to) || from > to

  const chartOpt = useMemo(() => {
    if (!rep) return null
    const c = chartColors()
    if (rep.meta.kind === 'cash_flow') {
      const rows = rep.rows.filter((r) => !r.emphasis)
      const val = (r: typeof rows[number], i: number) => { const x = r.cells[i]; return x?.t === 'money' ? toNumber(x.v) : 0 }
      return { grid: { left: 60, right: 16, top: 30, bottom: 28 }, tooltip: { trigger: 'axis' }, legend: { top: 0, textStyle: { color: c.fg } }, xAxis: { type: 'category', data: rows.map((r) => (r.cells[0]?.t === 'text' ? r.cells[0].v : '')), axisLabel: { color: c.fg } }, yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } }, series: [{ name: 'Income', type: 'bar', data: rows.map((r) => val(r, 1)), itemStyle: { color: c.accent } }, { name: 'Expenses', type: 'bar', data: rows.map((r) => val(r, 2)), itemStyle: { color: c.danger, decal: { symbol: 'rect', dashArrayX: 4, dashArrayY: 4, rotation: 0.6 } } }] }
    }
    if (rep.meta.kind === 'spending_by_category' || rep.meta.kind === 'spending_by_payee') {
      const rows = rep.rows.filter((r) => !r.emphasis).slice(0, 10)
      return { tooltip: { trigger: 'item' }, series: [{ type: 'pie', radius: ['45%', '75%'], label: { color: c.fg }, data: rows.map((r) => ({ name: r.cells[0]?.t === 'text' ? r.cells[0].v : '', value: r.cells[1]?.t === 'money' ? toNumber(r.cells[1].v) : 0 })) }] }
    }
    return null
  }, [rep])

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="no-print mb-4 text-xl font-semibold">Reports</h1>
      <Card className="no-print mb-4 p-4">
        <div className="grid gap-3 md:grid-cols-4">
          <Field label="Report"><Select value={kind} onChange={(e) => { setKind(e.target.value); setDrillRow(null) }}>{(kinds.data ?? []).map((k) => <option key={k.key} value={k.key}>{k.title}</option>)}</Select></Field>
          <Field label="Date range"><Select value={range} onChange={(e) => { const k = e.target.value as RangeKey; setRange(k); if (k !== 'custom') { const r = rangeFor(k); setFrom(r.from); setTo(r.to) } }}>{(Object.keys(RANGE_LABELS) as RangeKey[]).map((k) => <option key={k} value={k}>{RANGE_LABELS[k]}</option>)}</Select></Field>
          <Field label="From"><Input type="date" value={from} onChange={(e) => { setFrom(e.target.value); setRange('custom') }} /></Field>
          <Field label="To" error={badRange ? 'Check the dates' : null}><Input type="date" value={to} onChange={(e) => { setTo(e.target.value); setRange('custom') }} /></Field>
          {kind === 'budget_vs_actual' && <>
            <Field label="Budget"><Select value={budgetId} onChange={(e) => setBudgetId(e.target.value)}>{(budgets.data ?? []).map((b) => <option key={b.id} value={b.id}>{b.name}</option>)}</Select></Field>
            <Field label="Period (YYYY-MM or YYYY)"><Input value={period} onChange={(e) => setPeriod(e.target.value)} /></Field>
          </>}
          <MultiPick label="Accounts" options={(accounts.data?.accounts ?? []).map((a) => ({ id: a.id, name: a.name }))} value={filters.accounts} onChange={(v) => setFilters({ ...filters, accounts: v })} />
          <MultiPick label="Categories" options={(cats.data ?? []).filter((c) => !c.is_system).map((c) => ({ id: c.id, name: `${c.name} (${c.kind})` }))} value={filters.categories} onChange={(v) => setFilters({ ...filters, categories: v })} />
          <Field label="Business or personal"><Select value={filters.classification ?? ''} onChange={(e) => setFilters({ ...filters, classification: (e.target.value || null) as ReportFilters['classification'] })}><option value="">Both</option><option value="personal">Personal</option><option value="business">Business</option></Select></Field>
          <Field label="Status"><Select value={filters.status ?? ''} onChange={(e) => setFilters({ ...filters, status: (e.target.value || null) as ReportFilters['status'] })}><option value="">Any</option><option value="pending">Pending</option><option value="cleared">Cleared</option><option value="reconciled">Reconciled</option></Select></Field>
          <Field label="Tags (comma separated)" className="md:col-span-2"><Input value={tags} onChange={(e) => setTags(e.target.value)} /></Field>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Button variant="primary" disabled={badRange} onClick={() => { setSubmitted(request); setDrillRow(null) }}><Play size={14} /> Run report</Button>
          <Button disabled={badRange || exp.isPending} onClick={() => exp.mutate('csv')}><Download size={14} /> Export CSV</Button>
          <Button disabled={badRange || exp.isPending} onClick={() => exp.mutate('xlsx')}><Download size={14} /> Export XLSX</Button>
          <Button disabled={badRange || exp.isPending} onClick={() => exp.mutate('html')}><FileText size={14} /> Export HTML</Button>
          <Button disabled={!rep} onClick={() => window.print()}><Printer size={14} /> Print</Button>
          <div className="flex-1" />
          <Input aria-label="Name for saved configuration" className="w-48" placeholder="Save as…" value={saveName} onChange={(e) => setSaveName(e.target.value)} />
          <Button disabled={!saveName.trim() || save.isPending} onClick={() => save.mutate()}><Save size={14} /> Save</Button>
        </div>
        {(saved.data ?? []).length > 0 && <div className="mt-3 flex flex-wrap items-center gap-2 text-sm"><span className="text-muted">Saved:</span>{(saved.data ?? []).map((s) => <span key={s.id} className="inline-flex items-center rounded bg-panel2"><button className="px-2 py-1 hover:underline" onClick={() => loadSaved(s.request)}>{s.name}</button><button aria-label={`Delete saved report ${s.name}`} className="px-1 text-muted hover:text-danger" onClick={() => del.mutate(s.id)}><Trash2 size={12} /></button></span>)}</div>}
      </Card>
      {run.isFetching && <Spinner />}
      <ErrorNote error={run.error} />
      {rep && (
        <article aria-label={rep.meta.title}>
          <header className="mb-3"><h2 className="text-lg font-semibold">{rep.meta.title}</h2>
            <p className="text-sm text-muted">{rep.meta.from} → {rep.meta.to} · values in {rep.meta.reporting_currency} · valued {rep.meta.valuation_date}{rep.meta.budget ? ` · ${rep.meta.budget}` : ''}</p>
            <p className="text-xs text-muted">{rep.meta.basis}. Generated {new Date(rep.meta.generated_at).toLocaleString()}.</p></header>
          {rep.meta.missing_data.map((m) => <p key={m} className="mb-2 flex items-center gap-2 rounded-md bg-warnsoft px-3 py-2 text-sm text-warn"><AlertTriangle size={14} />{m}</p>)}
          {chartOpt && <Card className="no-print mb-4 p-3"><Chart option={chartOpt} label={`${rep.meta.title} chart`} height={240} /><p className="text-xs text-muted">The table below has the same data.</p></Card>}
          <Card className="overflow-x-auto">
            <table className="w-full text-sm"><caption className="sr-only">{rep.meta.title}</caption>
              <thead className="bg-panel2 text-xs text-muted"><tr>{rep.columns.map((c) => <th key={c.key} className={`px-3 py-2 ${c.numeric ? 'text-right' : 'text-left'}`}>{c.label}</th>)}</tr></thead>
              <tbody>{rep.rows.length === 0 && <tr><td colSpan={rep.columns.length} className="p-4 text-center text-muted">No data for this selection.</td></tr>}
                {rep.rows.map((r, i) => {
                  const label = r.cells[0]?.t === 'text' ? r.cells[0].v : ''
                  return (
                    <tr key={i} className={`border-t border-border ${r.emphasis ? 'bg-panel2 font-semibold' : ''} ${r.drill ? 'cursor-pointer hover:bg-panel2' : ''}`}
                      onClick={() => r.drill && setDrillRow({ label, drill: r.drill })} tabIndex={r.drill ? 0 : undefined}
                      onKeyDown={(e) => { if (r.drill && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); setDrillRow({ label, drill: r.drill }) } }}>
                      {r.cells.map((c, j) => <td key={j} className={`px-3 py-1.5 ${rep.columns[j]?.numeric ? 'text-right' : ''}`}><CellView c={c} /></td>)}
                    </tr>
                  )
                })}</tbody></table>
          </Card>
          <p className="no-print mt-2 text-xs text-muted">Select a row to see the transactions behind it.</p>
          {drillRow && <Drilldown label={drillRow.label} rows={drill.data} loading={drill.isLoading} onClose={() => setDrillRow(null)} />}
        </article>
      )}
    </div>
  )
}

function Drilldown({ label, rows, loading, onClose }: { label: string; rows?: DrillRow[]; loading: boolean; onClose: () => void }) {
  const go = useSession((s) => s.go)
  return (
    <Card className="mt-4 p-3" role="region" aria-label={`Transactions for ${label}`}>
      <div className="mb-2 flex items-center justify-between"><h3 className="font-medium">Transactions: {label} <Badge>{rows?.length ?? 0}</Badge></h3><Button size="sm" variant="ghost" onClick={onClose}>Close</Button></div>
      {loading ? <Spinner /> : (
        <table className="w-full text-sm"><thead className="text-left text-xs text-muted"><tr><th className="py-1">Date</th><th>Payee</th><th>Category</th><th>Account</th><th>Memo</th><th className="text-right">Amount</th></tr></thead>
          <tbody>{(rows ?? []).map((r) => <tr key={`${r.entry_id}-${r.category}`} className="border-t border-border"><td className="num py-1">{r.date}</td><td>{r.payee ?? ''}</td><td>{r.category}</td><td className="text-muted">{r.account}</td><td className="text-muted">{r.memo}</td><td className="num text-right">{formatMoney(r.amount)}</td></tr>)}</tbody></table>
      )}
      <button className="mt-2 text-xs underline" onClick={() => go('transactions')}>Open the register</button>
    </Card>
  )
}
