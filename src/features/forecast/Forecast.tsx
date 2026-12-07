import { useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney, parseAmount, toNumber } from '@/lib/money'
import { addDays, today, isValidIsoDate } from '@/lib/dates'
import type { ForecastBaseline, ForecastRequest, OneOff } from '@/lib/types'
import { Badge, Button, Card, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { Chart, chartColors } from '@/components/Chart'
import { useSession } from '@/stores/session'

const SOURCE: Record<string, string> = { recorded: 'Recorded', overdue: 'Overdue bill', schedule: 'Scheduled', loan: 'Loan payment', one_off: 'One-off' }

export function Forecast() {
  const workspace = useSession((s) => s.workspace)
  const cur = workspace?.reporting_currency ?? 'USD'
  const [horizon, setHorizon] = useState(180)
  const [mode, setMode] = useState<'average' | 'none' | 'fixed'>('average')
  const [lookback, setLookback] = useState(3)
  const [fixed, setFixed] = useState('')
  const [minimum, setMinimum] = useState('')
  const [oneOffs, setOneOffs] = useState<OneOff[]>([])
  const [draft, setDraft] = useState({ date: addDays(today(), 14), label: '', amount: '' })

  const fixedM = fixed.trim() ? parseAmount(fixed, cur) : null
  const minM = minimum.trim() ? parseAmount(minimum, cur) : null
  const baseline: ForecastBaseline | null = mode === 'none' ? { kind: 'none' } : mode === 'average' ? { kind: 'average', lookback_months: lookback } : fixedM && BigInt(fixedM.minor) >= 0n ? { kind: 'fixed', monthly: fixedM } : null
  const problem = mode === 'fixed' && !baseline ? 'Enter the monthly amount, like 1500.00.' : minimum.trim() && !minM ? 'Minimum balance must be an amount like 500.00.' : null
  const req: ForecastRequest | null = baseline && !problem ? { today: today(), horizon_days: horizon, currency: cur, accounts: [], baseline, minimum_balance: minM, one_offs: oneOffs, include_loans: true } : null
  const f = useQuery({ queryKey: ['forecast', JSON.stringify(req)], queryFn: () => api.forecast(req as ForecastRequest), enabled: req !== null })

  const draftM = parseAmount(draft.amount, cur)
  const draftOk = isValidIsoDate(draft.date) && draft.date > today() && draft.label.trim().length > 0 && draftM !== null && draftM.minor !== '0'
  const option = useMemo(() => {
    if (!f.data) return {}
    const c = chartColors()
    const pts = f.data.days
    return {
      grid: { left: 70, right: 16, top: 16, bottom: 28 }, tooltip: { trigger: 'axis' },
      xAxis: { type: 'category', data: pts.map((p) => p.date), axisLabel: { color: c.fg } },
      yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } },
      series: [{ name: 'Projected cash', type: 'line', showSymbol: false, data: pts.map((p) => toNumber(p.balance)), lineStyle: { color: c.accent, width: 2 }, areaStyle: { color: c.accent, opacity: 0.1 } }],
    }
  }, [f.data])
  const d = f.data
  const negative = d ? BigInt(d.lowest.balance.minor) < 0n : false

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Cash Flow Forecast</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        A projection of your cash accounts from what you have scheduled and how you usually spend, not a prediction. Change the assumptions to see what happens. It never moves money or creates transactions.
      </p>
      <Card className="mb-4 p-4">
        <div className="flex flex-wrap items-end gap-3">
          <Field label="Look ahead"><Select value={horizon} onChange={(e) => setHorizon(Number(e.target.value))}>
            <option value={30}>30 days</option><option value={90}>90 days</option><option value={180}>6 months</option><option value={365}>1 year</option><option value={730}>2 years</option></Select></Field>
          <Field label="Everyday spending"><Select value={mode} onChange={(e) => setMode(e.target.value as typeof mode)}>
            <option value="average">Average of past months</option><option value="fixed">Fixed monthly amount</option><option value="none">None (only scheduled items)</option></Select></Field>
          {mode === 'average' && <Field label="Months to average"><Select value={lookback} onChange={(e) => setLookback(Number(e.target.value))}>{[1, 2, 3, 6, 12].map((n) => <option key={n} value={n}>{n}</option>)}</Select></Field>}
          {mode === 'fixed' && <Field label={`Per month (${cur})`}><Input className="w-32" inputMode="decimal" value={fixed} onChange={(e) => setFixed(e.target.value)} /></Field>}
          <Field label="Warn me below" hint="Optional safety cushion"><Input className="w-32" inputMode="decimal" placeholder="0.00" value={minimum} onChange={(e) => setMinimum(e.target.value)} /></Field>
        </div>
        {problem && <p role="alert" className="mt-2 text-xs text-danger">{problem}</p>}
        <fieldset className="mt-4">
          <legend className="mb-1 text-xs font-medium text-muted">One-off items (a purchase, a bonus, a tax bill)</legend>
          <div className="flex flex-wrap items-end gap-2">
            <Field label="Date"><Input type="date" value={draft.date} onChange={(e) => setDraft({ ...draft, date: e.target.value })} /></Field>
            <Field label="What"><Input className="w-48" value={draft.label} onChange={(e) => setDraft({ ...draft, label: e.target.value })} /></Field>
            <Field label="Amount (negative = money out)"><Input className="w-40" inputMode="decimal" value={draft.amount} onChange={(e) => setDraft({ ...draft, amount: e.target.value })} /></Field>
            <Button disabled={!draftOk} onClick={() => { setOneOffs([...oneOffs, { date: draft.date, label: draft.label.trim(), amount: draftM as NonNullable<typeof draftM> }]); setDraft({ ...draft, label: '', amount: '' }) }}><Plus size={14} /> Add</Button>
          </div>
          {oneOffs.length > 0 && <ul className="mt-2 text-sm">{oneOffs.map((o, i) => (
            <li key={i} className="flex items-center gap-2">{o.date} · {o.label} · <span className="num">{formatMoney(o.amount, { sign: true })}</span>
              <Button size="icon" variant="ghost" aria-label={`Remove ${o.label}`} onClick={() => setOneOffs(oneOffs.filter((_, j) => j !== i))}><Trash2 size={14} /></Button></li>))}</ul>}
        </fieldset>
      </Card>

      {f.isFetching && !d && <Spinner />}
      <ErrorNote error={f.error} />
      {d && (
        <div className="space-y-4">
          {d.warnings.map((w) => <p key={w} role="note" className="text-sm text-warn">{w}</p>)}
          {d.first_below_minimum && (
            <p role="alert" className="rounded-md bg-dangersoft px-3 py-2 text-sm text-danger">
              {BigInt(d.first_below_minimum.balance.minor) < 0n ? 'Shortfall:' : 'Heads up:'} your cash is projected to drop to <b className="num">{formatMoney(d.first_below_minimum.balance)}</b> on <b>{d.first_below_minimum.date}</b>{minM ? ` (below your ${formatMoney(minM)} cushion)` : ''}.
            </p>
          )}
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
            <Tile label="Cash today" value={formatMoney(d.starting_balance)} />
            <Tile label={`Cash on ${d.end_date}`} value={formatMoney(d.ending_balance)} />
            <Tile label="Lowest point" value={formatMoney(d.lowest.balance)} sub={d.lowest.date} bad={negative} />
            <Tile label="Money in" value={formatMoney(d.total_in)} />
            <Tile label="Money out" value={formatMoney(d.total_out)} sub={BigInt(d.baseline_total.minor) > 0n ? `incl. ${formatMoney(d.baseline_total)} everyday spending` : undefined} />
          </div>
          <Card className="p-4">
            <h2 className="mb-2 font-medium">Projected cash balance</h2>
            <Chart option={option} label={`Projected cash from ${d.start_date} to ${d.end_date}`} height={280} />
            <table aria-label="Forecast by month" className="mt-3 w-full min-w-[32rem] text-sm">
              <thead className="text-left text-xs text-muted"><tr><th className="py-1">Month</th><th className="text-right">Money in</th><th className="text-right">Money out</th><th className="text-right">Cash at month end</th></tr></thead>
              <tbody>{d.months.map((m) => <tr key={m.month} className="border-t border-border"><td className="py-1">{m.month}</td><td className="num text-right">{formatMoney(m.inflow)}</td><td className="num text-right">{formatMoney(m.outflow)}</td><td className="num text-right font-medium">{formatMoney(m.ending_balance)}</td></tr>)}</tbody>
            </table>
          </Card>
          <Card className="overflow-x-auto p-4">
            <h2 className="mb-2 font-medium">What is in the forecast</h2>
            {d.events.length === 0 ? <p className="text-sm text-muted">No scheduled or recorded items in this period. Add recurring bills and income under Bills and Income.</p> : (
              <table aria-label="Forecast items" className="w-full min-w-[36rem] text-sm">
                <thead className="text-left text-xs text-muted"><tr><th className="py-1">Date</th><th>Item</th><th>Source</th><th className="text-right">Amount</th></tr></thead>
                <tbody>{d.events.map((e, i) => <tr key={i} className="border-t border-border"><td className="py-1 whitespace-nowrap">{e.date}</td><td>{e.label} {e.estimated && <Badge tone="neutral">estimate</Badge>}</td><td>{SOURCE[e.source] ?? e.source}</td><td className="num text-right">{formatMoney(e.amount, { sign: true })}</td></tr>)}</tbody>
              </table>
            )}
          </Card>
          <details className="text-sm"><summary className="cursor-pointer text-muted">How this is calculated</summary>
            <ul className="mt-2 list-disc space-y-1 pl-5 text-muted">{d.assumptions.map((a) => <li key={a}>{a}</li>)}</ul></details>
        </div>
      )}
    </div>
  )
}

function Tile({ label, value, sub, bad }: { label: string; value: string; sub?: string; bad?: boolean }) {
  return <Card className="p-3"><div className="text-xs text-muted">{label}</div><div className={`num text-lg font-semibold ${bad ? 'text-danger' : ''}`}>{value}</div>{sub && <div className="text-xs text-muted">{sub}</div>}</Card>
}
