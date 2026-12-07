import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, ArrowDown, ArrowUp, Eye, EyeOff, SlidersHorizontal } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney, isNegative, toNumber } from '@/lib/money'
import type { Dashboard as D } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Spinner } from '@/components/ui'
import { Chart, chartColors } from '@/components/Chart'
import { useSession } from '@/stores/session'
import { useUi } from '@/stores/ui'
import { RANGE_LABELS, addDays, currentYm, today, ymLabel } from '@/lib/dates'

type WidgetId = 'tiles' | 'networth' | 'cashflow' | 'categories' | 'accounts' | 'recent' | 'bills' | 'budget' | 'goals'
interface WidgetCfg { id: WidgetId; hidden: boolean; wide: boolean }
const TITLES: Record<WidgetId, string> = { tiles: 'Summary', networth: 'Net worth history', cashflow: 'Income vs expenses', categories: 'Spending by category', accounts: 'Accounts', recent: 'Recent transactions', bills: 'Upcoming bills and income', budget: 'Budget status', goals: 'Savings goals' }
const DEFAULT_LAYOUT: WidgetCfg[] = [
  { id: 'tiles', hidden: false, wide: true }, { id: 'networth', hidden: false, wide: false }, { id: 'cashflow', hidden: false, wide: false },
  { id: 'categories', hidden: false, wide: false }, { id: 'accounts', hidden: false, wide: false },
  { id: 'bills', hidden: false, wide: false }, { id: 'budget', hidden: false, wide: false }, { id: 'goals', hidden: false, wide: false }, { id: 'recent', hidden: false, wide: true },
]

function parseLayout(raw?: string): WidgetCfg[] {
  try {
    const saved = JSON.parse(raw ?? '[]') as WidgetCfg[]
    const known = saved.filter((w) => DEFAULT_LAYOUT.some((d) => d.id === w.id))
    return [...known, ...DEFAULT_LAYOUT.filter((d) => !known.some((k) => k.id === d.id))]
  } catch { return DEFAULT_LAYOUT }
}

export function Dashboard() {
  const range = useUi((s) => s.range)
  const { go, workspace } = useSession()
  const qc = useQueryClient()
  const [customizing, setCustomizing] = useState(false)
  const data = useQuery({ queryKey: ['dashboard', range.from, range.to], queryFn: () => api.dashboard(range.from, range.to) })
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settingsGet })
  const layout = useMemo(() => parseLayout(settings.data?.dashboard_layout), [settings.data])
  const save = useMutation({
    mutationFn: (l: WidgetCfg[]) => api.settingsSet('dashboard_layout', JSON.stringify(l)),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ['settings'] }),
  })
  const d = data.data
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-4 flex items-center gap-3">
        <div><h1 className="text-xl font-semibold">Dashboard</h1><p className="text-sm text-muted">{RANGE_LABELS[range.key]} · {range.from} → {range.to} · values in {workspace?.reporting_currency}</p></div>
        <div className="flex-1" />
        <Button onClick={() => setCustomizing(true)}><SlidersHorizontal size={14} /> Customize</Button>
      </div>
      {data.isLoading && <Spinner />}
      <ErrorNote error={data.error} />
      {d?.warnings.map((w) => <p key={w} className="mb-3 flex items-center gap-2 rounded-md bg-warnsoft px-3 py-2 text-sm text-warn"><AlertTriangle size={16} />{w}<button className="ml-auto underline" onClick={() => go('settings')}>Add rate</button></p>)}
      {d && (
        <div className="grid gap-4 lg:grid-cols-2">
          {layout.filter((w) => !w.hidden).map((w) => (
            <Card key={w.id} className={`p-4 ${w.wide ? 'lg:col-span-2' : ''}`}>
              <h2 className="mb-3 text-sm font-medium text-muted">{TITLES[w.id]}</h2>
              <Widget id={w.id} d={d} />
            </Card>
          ))}
        </div>
      )}
      <Customize open={customizing} onClose={() => setCustomizing(false)} layout={layout} onChange={(l) => save.mutate(l)} />
    </div>
  )
}

function Tile({ label, value, tone, hint }: { label: string; value: string; tone?: 'good' | 'bad'; hint?: string }) {
  return (
    <div className="rounded-md bg-panel2 p-3">
      <div className="text-xs text-muted">{label}</div>
      <div className={`num text-xl font-semibold ${tone === 'bad' ? 'text-danger' : ''}`}>{value}</div>
      {hint && <div className="text-xs text-muted">{hint}</div>}
    </div>
  )
}

function Widget({ id, d }: { id: WidgetId; d: D }) {
  switch (id) {
    case 'tiles': {
      const f = d.flow, n = d.net_worth
      const cf = isNegative(f.net_cash_flow)
      return (
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
          <Tile label="Net worth" value={formatMoney(n.net_worth)} tone={isNegative(n.net_worth) ? 'bad' : undefined} hint={`as of ${n.as_of}`} />
          <Tile label="Total assets" value={formatMoney(n.assets)} />
          <Tile label="Total liabilities (owed)" value={formatMoney(n.liabilities_owed)} />
          <Tile label="Available cash" value={formatMoney(n.available_cash)} hint="checking, savings, cash, wallets" />
          <Tile label="Income" value={formatMoney(f.income)} />
          <Tile label="Expenses" value={formatMoney(f.expenses)} />
          <Tile label="Net cash flow" value={`${cf ? '▼ ' : '▲ '}${formatMoney(f.net_cash_flow)}`} tone={cf ? 'bad' : 'good'} />
          <Tile label="Savings rate" value={f.savings_rate_pct ? `${f.savings_rate_pct}%` : '—'} hint={f.savings_rate_pct ? undefined : 'needs income in range'} />
        </div>
      )
    }
    case 'networth': {
      const pts = d.series.filter((p) => p.net_worth)
      return <ChartWithTable label="Net worth by month" rows={pts.map((p) => [p.month, formatMoney(p.net_worth as NonNullable<typeof p.net_worth>)])} cols={['Month', 'Net worth']}
        option={() => { const c = chartColors(); return { grid: { left: 60, right: 16, top: 16, bottom: 28 }, tooltip: { trigger: 'axis' }, xAxis: { type: 'category', data: pts.map((p) => p.month), axisLabel: { color: c.fg } }, yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } }, series: [{ type: 'line', smooth: false, data: pts.map((p) => toNumber(p.net_worth as NonNullable<typeof p.net_worth>)), lineStyle: { color: c.accent, width: 2 }, itemStyle: { color: c.accent }, areaStyle: { color: c.accent, opacity: 0.1 } }] } }} />
    }
    case 'cashflow':
      return <ChartWithTable label="Income and expenses by month" cols={['Month', 'Income', 'Expenses']} rows={d.series.map((p) => [p.month, formatMoney(p.income), formatMoney(p.expenses)])}
        option={() => { const c = chartColors(); return { grid: { left: 60, right: 16, top: 30, bottom: 28 }, tooltip: { trigger: 'axis' }, legend: { top: 0, textStyle: { color: c.fg } }, xAxis: { type: 'category', data: d.series.map((p) => p.month), axisLabel: { color: c.fg } }, yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } }, series: [{ name: 'Income', type: 'bar', data: d.series.map((p) => toNumber(p.income)), itemStyle: { color: c.accent } }, { name: 'Expenses', type: 'bar', data: d.series.map((p) => toNumber(p.expenses)), itemStyle: { color: c.danger, decal: { symbol: 'rect', dashArrayX: 4, dashArrayY: 4, rotation: 0.6 } }, }] } }} />
    case 'categories': {
      const top = d.flow.by_category.slice(0, 8)
      if (!top.length) return <p className="text-sm text-muted">No spending in this period.</p>
      return <ChartWithTable label="Spending by category" cols={['Category', 'Amount']} rows={d.flow.by_category.map((c) => [c.name, formatMoney(c.amount)])}
        option={() => { const c = chartColors(); return { tooltip: { trigger: 'item' }, series: [{ type: 'pie', radius: ['45%', '75%'], label: { color: c.fg }, data: top.map((x) => ({ name: x.name, value: toNumber(x.amount) })) }] } }} />
    }
    case 'accounts':
      return <AccountList d={d} />
    case 'bills': return <BillsWidget />
    case 'budget': return <BudgetWidget />
    case 'goals': return <GoalsWidget />
    case 'recent':
      return d.recent.length === 0 ? <p className="text-sm text-muted">No transactions yet.</p> : (
        <table className="w-full text-sm"><thead className="text-left text-xs text-muted"><tr><th className="py-1">Date</th><th>Payee</th><th>Account</th><th className="text-right">Amount</th></tr></thead>
          <tbody>{d.recent.map((r) => (
            <tr key={r.entry_id} className="border-t border-border"><td className="num py-1.5">{r.date}</td><td>{r.payee ?? r.kind}</td><td className="text-muted">{r.account_name}</td>
              <td className={`num text-right ${isNegative(r.amount) ? 'text-danger' : 'text-accent'}`}>{isNegative(r.amount) ? <ArrowDown size={12} className="mr-1 inline" /> : <ArrowUp size={12} className="mr-1 inline" />}{formatMoney(r.amount)}</td></tr>
          ))}</tbody></table>
      )
  }
}

function BillsWidget() {
  const go = useSession((s) => s.go)
  const t = today()
  const q = useQuery({ queryKey: ['bills', addDays(t, -60), addDays(t, 30), t], queryFn: () => api.bills(addDays(t, -60), addDays(t, 30), t) })
  const pend = (q.data ?? []).filter((o) => o.status === 'pending')
  const overdue = pend.filter((o) => o.overdue).length
  if (q.isLoading) return <Spinner />
  return (
    <div className="text-sm">
      {overdue > 0 && <p className="mb-2 rounded-md bg-dangersoft px-2 py-1 text-danger">▲ {overdue} overdue</p>}
      {pend.length === 0 ? <p className="text-muted">Nothing due soon.</p> : (
        <ul className="divide-y divide-border">{pend.slice(0, 5).map((o) => (
          <li key={o.id} className="flex justify-between py-1.5"><span><span className="num mr-2 text-muted">{o.due_date.slice(5)}</span>{o.name}{o.overdue ? <Badge tone="bad"> overdue</Badge> : null}</span><span className={`num ${o.kind === 'income' ? 'text-accent' : ''}`}>{o.kind === 'income' ? '+' : ''}{formatMoney(o.amount)}</span></li>
        ))}</ul>
      )}
      <button className="mt-2 text-xs text-info underline" onClick={() => go('bills')}>Open bills</button>
    </div>
  )
}

function BudgetWidget() {
  const go = useSession((s) => s.go)
  const budgets = useQuery({ queryKey: ['budgets'], queryFn: () => api.budgets(false) })
  const b = budgets.data?.find((x) => x.period_kind === 'monthly')
  const key = currentYm()
  const p = useQuery({ queryKey: ['planner', b?.id, key], enabled: !!b, queryFn: () => api.planner(b!.id, key, today()) })
  if (budgets.isLoading) return <Spinner />
  if (!b) return <div className="text-sm text-muted">No budget yet. <button className="text-info underline" onClick={() => go('budget')}>Create one</button></div>
  const rows = (p.data?.rows ?? []).filter((r) => r.kind === 'expense')
  const bad = rows.filter((r) => r.status === 'over' || r.status === 'warning').slice(0, 4)
  const t = p.data?.totals
  const used = t && BigInt(t.planned_expenses.minor) > 0n ? Number((BigInt(t.actual_expenses.minor) * 1000n) / BigInt(t.planned_expenses.minor)) / 10 : null
  return (
    <div className="text-sm">
      <div className="mb-1 flex justify-between"><span className="text-muted">{b.name} · {ymLabel(key)}</span><span className="num font-medium">{used === null ? '—' : `${used}% used`}</span></div>
      {t && <div className="num mb-2 text-xs text-muted">{formatMoney(t.actual_expenses)} of {formatMoney(t.planned_expenses)} planned</div>}
      <div className="mb-3 h-2 overflow-hidden rounded bg-panel2" role="progressbar" aria-label="Budget utilization" aria-valuenow={Math.min(100, used ?? 0)} aria-valuemin={0} aria-valuemax={100}><div className={`h-full ${used !== null && used > 100 ? 'bg-danger' : used !== null && used >= 85 ? 'bg-warn' : 'bg-accent'}`} style={{ width: `${Math.min(100, used ?? 0)}%` }} /></div>
      {bad.length > 0 && <ul>{bad.map((r) => <li key={r.category_id} className="flex justify-between py-0.5"><span>{r.status === 'over' ? '▲' : '!'} {r.name}</span><span className="num text-muted">{r.pct_used}%</span></li>)}</ul>}
      <button className="mt-2 text-xs text-info underline" onClick={() => go('budget')}>Open planner</button>
    </div>
  )
}

function GoalsWidget() {
  const go = useSession((s) => s.go)
  const q = useQuery({ queryKey: ['goals', today()], queryFn: () => api.goals(today()) })
  if (q.isLoading) return <Spinner />
  if (!q.data?.length) return <div className="text-sm text-muted">No goals yet. <button className="text-info underline" onClick={() => go('goals')}>Create one</button></div>
  return (
    <ul className="space-y-3 text-sm">{q.data.slice(0, 4).map((g) => (
      <li key={g.goal.id}><div className="flex justify-between"><span>{g.goal.name}</span><span className="num text-muted">{g.percent_funded}%</span></div>
        <div className="mt-1 h-1.5 overflow-hidden rounded bg-panel2" role="progressbar" aria-label={`${g.goal.name} progress`} aria-valuenow={Math.min(100, Number(g.percent_funded))} aria-valuemin={0} aria-valuemax={100}><div className="h-full bg-info" style={{ width: `${Math.min(100, Number(g.percent_funded))}%` }} /></div></li>
    ))}</ul>
  )
}

function AccountList({ d }: { d: D }) {
  const go = useSession((s) => s.go)
  const names = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const name = (id: number) => names.data?.accounts.find((a) => a.id === id)?.name ?? `Account #${id}`
  return (
    <ul className="divide-y divide-border text-sm">
      {d.accounts.filter((a) => a.include_in_networth).map((a) => (
        <li key={a.account_id}><button className="flex w-full items-center justify-between py-2 hover:bg-panel2" onClick={() => go('transactions', { accountId: a.account_id })}>
          <span>{name(a.account_id)} {a.kind === 'liability' ? <Badge tone="warn">owed</Badge> : null}</span>
          <span className="num">{formatMoney(a.kind === 'liability' && a.owed ? a.owed : a.ledger)}</span>
        </button></li>
      ))}
    </ul>
  )
}

function ChartWithTable({ option, label, cols, rows }: { option: () => import('echarts/core').EChartsCoreOption; label: string; cols: string[]; rows: string[][] }) {
  const theme = useUi((s) => s.theme)
  const opt = useMemo(() => option(), [option, theme]) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <>
      <Chart option={opt} label={label} />
      <details className="mt-2 text-sm"><summary className="cursor-pointer text-muted">View as table</summary>
        <table className="mt-2 w-full"><thead className="text-left text-xs text-muted"><tr>{cols.map((c) => <th key={c} className="py-1">{c}</th>)}</tr></thead>
          <tbody>{rows.map((r, i) => <tr key={i} className="border-t border-border">{r.map((c, j) => <td key={j} className="num py-1">{c}</td>)}</tr>)}</tbody></table></details>
    </>
  )
}

function Customize({ open, onClose, layout, onChange }: { open: boolean; onClose: () => void; layout: WidgetCfg[]; onChange: (l: WidgetCfg[]) => void }) {
  const move = (i: number, dir: -1 | 1) => { const l = [...layout]; const j = i + dir; if (j < 0 || j >= l.length) return; [l[i], l[j]] = [l[j] as WidgetCfg, l[i] as WidgetCfg]; onChange(l) }
  const patch = (i: number, p: Partial<WidgetCfg>) => onChange(layout.map((w, j) => (j === i ? { ...w, ...p } : w)))
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Customize dashboard" description="Saved separately for this workspace.">
      <ul className="space-y-2">
        {layout.map((w, i) => (
          <li key={w.id} className="flex items-center gap-2 rounded-md border border-border p-2 text-sm">
            <span className="flex-1">{TITLES[w.id]}</span>
            <Button size="icon" variant="ghost" aria-label={`Move ${TITLES[w.id]} up`} onClick={() => move(i, -1)} disabled={i === 0}><ArrowUp size={14} /></Button>
            <Button size="icon" variant="ghost" aria-label={`Move ${TITLES[w.id]} down`} onClick={() => move(i, 1)} disabled={i === layout.length - 1}><ArrowDown size={14} /></Button>
            <Button size="sm" variant="ghost" onClick={() => patch(i, { wide: !w.wide })}>{w.wide ? 'Wide' : 'Half'}</Button>
            <Button size="icon" variant="ghost" aria-label={w.hidden ? `Show ${TITLES[w.id]}` : `Hide ${TITLES[w.id]}`} onClick={() => patch(i, { hidden: !w.hidden })}>{w.hidden ? <EyeOff size={14} /> : <Eye size={14} />}</Button>
          </li>
        ))}
      </ul>
    </Dialog>
  )
}
