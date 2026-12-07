import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { formatMoney, parseAmount, toNumber } from '@/lib/money'
import { today } from '@/lib/dates'
import type { AssetRow, NetWorthHistory } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { Chart, chartColors } from '@/components/Chart'
import { useSession } from '@/stores/session'

export function NetWorth() {
  const [months, setMonths] = useState(12)
  const hist = useQuery({ queryKey: ['nw-history', months], queryFn: () => api.netWorthHistory(today(), months) })
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Net Worth and Assets</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        Month-end net worth from your transactions, valued at each month’s exchange rate. Property and investments are worth what you last recorded;
        recording a new value posts a visible adjustment, which is not income.
      </p>
      <Card className="mb-4 p-4">
        <div className="mb-3 flex items-center gap-3"><h2 className="font-medium">History</h2>
          <Select aria-label="History length" className="w-40" value={months} onChange={(e) => setMonths(Number(e.target.value))}>
            <option value={12}>Last 12 months</option><option value={24}>Last 24 months</option><option value={60}>Last 5 years</option>
          </Select></div>
        {hist.isLoading ? <Spinner /> : hist.data ? <History h={hist.data} /> : <ErrorNote error={hist.error} />}
      </Card>
      <Assets />
    </div>
  )
}

function History({ h }: { h: NetWorthHistory }) {
  const pts = h.points
  const option = useMemo(() => {
    const c = chartColors()
    const col = [c.accent, c.info, c.warn]
    return {
      grid: { left: 70, right: 16, top: 36, bottom: 28 }, tooltip: { trigger: 'axis' }, legend: { top: 0, textStyle: { color: c.fg } },
      xAxis: { type: 'category', data: pts.map((p) => p.month), axisLabel: { color: c.fg } },
      yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } },
      series: [
        ...[0, 1, 2].map((g) => ({ name: h.groups[g] ?? '', type: 'bar', stack: 'assets', data: pts.map((p) => toNumber(p.groups[g] ?? p.assets)), itemStyle: { color: col[g] } })),
        { name: 'Net worth', type: 'line', data: pts.map((p) => toNumber(p.net_worth)), lineStyle: { color: c.fg, width: 2 }, itemStyle: { color: c.fg } },
      ],
    }
  }, [pts, h.groups])
  const first = pts[0], last = pts[pts.length - 1]
  const change = first && last ? BigInt(last.net_worth.minor) - BigInt(first.net_worth.minor) : 0n
  return (
    <>
      {h.missing_rates.length > 0 && <p role="alert" className="mb-2 text-sm text-warn">No exchange rate for {h.missing_rates.join(', ')} in some months, so those accounts are left out of the totals. Add rates in Settings.</p>}
      {first && last && <p className="mb-2 text-sm">Net worth {formatMoney(last.net_worth)} at {last.month}, <b>{change >= 0n ? 'up' : 'down'} {formatMoney({ currency: last.net_worth.currency, minor: (change < 0n ? -change : change).toString() })}</b> since {first.month}.</p>}
      <Chart option={option} label="Net worth by month, with assets stacked by kind" height={300} />
      <details className="mt-2 text-sm"><summary className="cursor-pointer text-muted">View as table</summary>
        <table aria-label="Net worth history" className="mt-2 w-full min-w-[40rem] text-sm">
          <thead className="text-left text-xs text-muted"><tr><th className="py-1">Month</th>{h.groups.map((g) => <th key={g} className="text-right">{g}</th>)}<th className="text-right">Net worth</th></tr></thead>
          <tbody>{[...pts].reverse().map((p) => <tr key={p.month} className="border-t border-border"><td className="py-1">{p.month}</td>{p.groups.map((g, i) => <td key={i} className="num text-right">{formatMoney(g)}</td>)}<td className="num text-right font-medium">{formatMoney(p.net_worth)}</td></tr>)}</tbody>
        </table></details>
    </>
  )
}

function Assets() {
  const assets = useQuery({ queryKey: ['assets'], queryFn: api.assetsOverview })
  const [recording, setRecording] = useState<AssetRow | null>(null)
  const [viewing, setViewing] = useState<AssetRow | null>(null)
  const rows = assets.data ?? []
  return (
    <Card className="overflow-x-auto p-4">
      <h2 className="mb-2 font-medium">Property, investments and other assets</h2>
      {assets.isLoading ? <Spinner /> : rows.length === 0 ? <p className="text-sm text-muted">No non-cash assets yet. Add an account of type property, investment or other asset under Accounts.</p> : (
        <table aria-label="Assets" className="w-full min-w-[40rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Asset</th><th>Kind</th><th className="text-right">Current value</th><th>Last valued</th><th><span className="sr-only">Actions</span></th></tr></thead>
          <tbody>{rows.map((a) => (
            <tr key={a.account_id} className="border-b border-border">
              <td className="p-1 font-medium">{a.name}</td><td>{a.subtype.replace('_', ' ')}</td><td className="num text-right">{formatMoney(a.balance)}</td>
              <td>{a.last_valuation_date ?? <Badge tone="neutral">never valued</Badge>}</td>
              <td className="p-1 text-right whitespace-nowrap"><Button size="sm" onClick={() => setRecording(a)}>Record value</Button> <Button size="sm" variant="ghost" onClick={() => setViewing(a)}>History</Button></td>
            </tr>))}</tbody>
        </table>
      )}
      {recording && <RecordDialog a={recording} onClose={() => setRecording(null)} />}
      {viewing && <HistoryDialog a={viewing} onClose={() => setViewing(null)} />}
    </Card>
  )
}

function invalidate(qc: ReturnType<typeof useQueryClient>) {
  void qc.invalidateQueries({ queryKey: ['assets'] }); void qc.invalidateQueries({ queryKey: ['nw-history'] }); void qc.invalidateQueries({ queryKey: ['valuations'] })
  void qc.invalidateQueries({ queryKey: ['dashboard'] }); void qc.invalidateQueries({ queryKey: ['accounts'] })
}

function RecordDialog({ a, onClose }: { a: AssetRow; onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const cur = a.balance.currency
  const [value, setValue] = useState('')
  const [date, setDate] = useState(today())
  const [note, setNote] = useState('')
  const v = parseAmount(value, cur)
  const delta = v ? BigInt(v.minor) - BigInt(a.balance.minor) : null
  const save = useMutation({
    mutationFn: () => api.valuationRecord(a.account_id, date, v as NonNullable<typeof v>, note),
    onSuccess: () => { toast('success', `Recorded ${a.name} at ${formatMoney(v as NonNullable<typeof v>)}`); invalidate(qc); onClose() },
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} title={`Record value: ${a.name}`} description="What is it worth on this date? The difference from the current balance is posted as a valuation adjustment (not income or expense).">
      <div className="space-y-3">
        <Field label={`Value (${cur})`} error={value && !v ? 'Enter an amount like 325000.00.' : v && BigInt(v.minor) < 0n ? 'A value cannot be negative.' : null}><Input inputMode="decimal" value={value} onChange={(e) => setValue(e.target.value)} /></Field>
        <Field label="As of date"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label="Note (optional)"><Input value={note} maxLength={200} onChange={(e) => setNote(e.target.value)} placeholder="e.g. county appraisal" /></Field>
        {delta !== null && <p className="text-sm" role="status">Current balance {formatMoney(a.balance)} → change of <b className="num">{formatMoney({ currency: cur, minor: delta.toString() }, { sign: true })}</b>.</p>}
        <ErrorNote error={save.error} />
        <div className="flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!v || BigInt(v.minor) < 0n || save.isPending} onClick={() => save.mutate()}>Record value</Button></div>
      </div>
    </Dialog>
  )
}

function HistoryDialog({ a, onClose }: { a: AssetRow; onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const list = useQuery({ queryKey: ['valuations', a.account_id], queryFn: () => api.valuations(a.account_id) })
  const [reason, setReason] = useState('')
  const latest = list.data?.find((x) => !x.voided)
  const del = useMutation({
    mutationFn: () => api.valuationVoid((latest as NonNullable<typeof latest>).id, reason),
    onSuccess: () => { toast('success', 'Valuation voided; the adjustment was reversed'); setReason(''); invalidate(qc) },
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={`Valuation history: ${a.name}`} description="Only the most recent valuation can be voided. Voiding reverses its adjustment; nothing is deleted.">
      {list.isLoading ? <Spinner /> : (list.data ?? []).length === 0 ? <p className="text-sm text-muted">No valuations recorded.</p> : (
        <table aria-label="Valuations" className="w-full text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Date</th><th className="text-right">Value</th><th className="text-right">Change</th><th>Note</th><th><span className="sr-only">Actions</span></th></tr></thead>
          <tbody>{(list.data ?? []).map((v) => (
            <tr key={v.id} className={`border-b border-border ${v.voided ? 'opacity-60' : ''}`}><td className="p-1">{v.date}</td><td className="num text-right">{formatMoney(v.value)}</td><td className="num text-right">{formatMoney(v.delta, { sign: true })}</td><td>{v.note}</td><td>{v.voided && <Badge tone="neutral">voided</Badge>}</td></tr>))}</tbody>
        </table>
      )}
      {latest && (
        <div className="mt-4 flex items-end gap-2">
          <Field label="Reason for voiding the latest valuation" className="flex-1"><Input value={reason} onChange={(e) => setReason(e.target.value)} /></Field>
          <Button variant="danger" disabled={!reason.trim() || del.isPending} onClick={() => del.mutate()}>Void latest</Button>
        </div>
      )}
      <ErrorNote error={del.error} />
    </Dialog>
  )
}
