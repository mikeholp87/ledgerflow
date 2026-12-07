import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { formatMoney, toNumber } from '@/lib/money'
import { addDays, isValidIsoDate, today } from '@/lib/dates'
import type { Money, Pnl } from '@/lib/types'
import { Badge, Button, Card, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { Chart, chartColors } from '@/components/Chart'
import { useSession } from '@/stores/session'

type Tab = 'pnl' | 'aging' | 'tax' | 'organise' | 'export'
const TABS: [Tab, string][] = [['pnl', 'Profit and loss'], ['aging', 'Who owes you'], ['tax', 'Sales tax'], ['organise', 'Tax organisation'], ['export', 'Accountant export']]

export function BusinessReports() {
  const [tab, setTab] = useState<Tab>('pnl')
  const [preset, setPreset] = useState<'this' | 'last' | 'custom'>('this')
  const fy = useQuery({ queryKey: ['fiscal-year', today()], queryFn: () => api.businessFiscalYear(today()) })
  const prev = useQuery({ queryKey: ['fiscal-year-prev', fy.data?.from], queryFn: () => api.businessFiscalYear(addDays(fy.data?.from ?? today(), -1)), enabled: !!fy.data })
  const [cFrom, setCFrom] = useState(`${new Date().getFullYear()}-01-01`)
  const [cTo, setCTo] = useState(today())
  const range = preset === 'this' ? fy.data : preset === 'last' ? prev.data : { from: cFrom, to: cTo, label: 'Custom' }
  const valid = !!range && isValidIsoDate(range.from) && isValidIsoDate(range.to) && range.from <= range.to
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Business Reports</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">Reports on transactions marked “business”. They are organising aids for you and your accountant, not tax advice or statutory accounts.</p>
      <div className="mb-3 flex flex-wrap items-end gap-3">
        <Field label="Period"><Select value={preset} onChange={(e) => setPreset(e.target.value as typeof preset)}>
          <option value="this">This fiscal year{fy.data ? ` (${fy.data.label})` : ''}</option><option value="last">Last fiscal year{prev.data ? ` (${prev.data.label})` : ''}</option><option value="custom">Custom dates</option></Select></Field>
        {preset === 'custom' && <><Field label="From"><Input type="date" value={cFrom} onChange={(e) => setCFrom(e.target.value)} /></Field><Field label="To"><Input type="date" value={cTo} onChange={(e) => setCTo(e.target.value)} /></Field></>}
        {range && valid && <span className="pb-2 text-sm text-muted">{range.from} to {range.to}</span>}
      </div>
      {!valid && range && <p role="alert" className="mb-3 text-sm text-danger">Enter a valid period (the start date must not be after the end date).</p>}
      <div role="tablist" aria-label="Business reports" className="mb-4 flex flex-wrap gap-1 border-b border-border">
        {TABS.map(([id, label]) => <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)} className={`-mb-px border-b-2 px-3 py-2 text-sm ${tab === id ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-fg'}`}>{label}</button>)}
      </div>
      {valid && range ? (
        <>
          {tab === 'pnl' && <PnlTab from={range.from} to={range.to} />}
          {tab === 'aging' && <AgingTab />}
          {tab === 'tax' && <SalesTaxTab from={range.from} to={range.to} />}
          {tab === 'organise' && <OrganiseTab from={range.from} to={range.to} />}
          {tab === 'export' && <ExportTab from={range.from} to={range.to} />}
        </>
      ) : <Spinner />}
    </div>
  )
}

const Note = ({ children }: { children: React.ReactNode }) => <p className="mt-2 text-xs text-muted">{children}</p>

function PnlTab({ from, to }: { from: string; to: string }) {
  const q = useQuery({ queryKey: ['biz-pnl', from, to], queryFn: () => api.businessPnl(from, to) })
  const p = q.data
  const option = useMemo(() => {
    if (!p) return {}
    const c = chartColors()
    return {
      grid: { left: 70, right: 16, top: 36, bottom: 28 }, tooltip: { trigger: 'axis' }, legend: { top: 0, textStyle: { color: c.fg } },
      xAxis: { type: 'category', data: p.months, axisLabel: { color: c.fg } }, yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } },
      series: [
        { name: 'Income', type: 'bar', data: p.income_by_month.map(toNumber), itemStyle: { color: c.accent } },
        { name: 'Expenses', type: 'bar', data: p.expenses_by_month.map(toNumber), itemStyle: { color: c.danger, decal: { symbol: 'rect', dashArrayX: 4, dashArrayY: 4, rotation: 0.6 } } },
      ],
    }
  }, [p])
  if (q.isLoading) return <Spinner />
  if (!p) return <ErrorNote error={q.error} />
  const colHead = p.months.map((m) => <th key={m} className="text-right">{m}</th>)
  const money = (m: Money) => <td className="num text-right">{formatMoney(m)}</td>
  return (
    <div className="space-y-4">
      {p.missing_rates.length > 0 && <p role="alert" className="text-sm text-warn">No exchange rate for {p.missing_rates.join(', ')}; those amounts are left out.</p>}
      <div className="grid gap-3 sm:grid-cols-3">
        <Card className="p-3"><div className="text-xs text-muted">Income</div><div className="num text-lg font-semibold">{formatMoney(p.income_total)}</div></Card>
        <Card className="p-3"><div className="text-xs text-muted">Expenses</div><div className="num text-lg font-semibold">{formatMoney(p.expenses_total)}</div></Card>
        <Card className="p-3"><div className="text-xs text-muted">Net profit</div><div className={`num text-lg font-semibold ${p.net_total.minor.startsWith('-') ? 'text-danger' : ''}`}>{formatMoney(p.net_total, { sign: true })}</div></Card>
      </div>
      <Card className="p-4"><Chart option={option} label="Business income and expenses by month" height={240} /></Card>
      <Card className="overflow-x-auto p-4">
        <table aria-label="Profit and loss" className="w-full min-w-[40rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="py-1">Category</th>{colHead}<th className="text-right">Total</th></tr></thead>
          <tbody>
            <tr><th scope="rowgroup" colSpan={p.months.length + 2} className="pt-2 text-left text-xs uppercase text-muted">Income</th></tr>
            {p.income.map((l) => <tr key={l.category_id} className="border-b border-border"><td className="py-1">{l.name}</td>{l.months.map((m, i) => <td key={i} className="num text-right">{formatMoney(m)}</td>)}{money(l.total)}</tr>)}
            <tr className="font-semibold"><td className="py-1">Total income</td>{p.income_by_month.map((m, i) => <td key={i} className="num text-right">{formatMoney(m)}</td>)}{money(p.income_total)}</tr>
            <tr><th scope="rowgroup" colSpan={p.months.length + 2} className="pt-3 text-left text-xs uppercase text-muted">Expenses</th></tr>
            {p.expenses.map((l) => <tr key={l.category_id} className="border-b border-border"><td className="py-1">{l.name}</td>{l.months.map((m, i) => <td key={i} className="num text-right">{formatMoney(m)}</td>)}{money(l.total)}</tr>)}
            <tr className="font-semibold"><td className="py-1">Total expenses</td>{p.expenses_by_month.map((m, i) => <td key={i} className="num text-right">{formatMoney(m)}</td>)}{money(p.expenses_total)}</tr>
            <tr className="border-t border-border font-semibold"><td className="py-2">Net profit</td>{p.net_by_month.map((m, i) => <td key={i} className="num text-right">{formatMoney(m, { sign: true })}</td>)}<td className="num text-right">{formatMoney(p.net_total, { sign: true })}</td></tr>
          </tbody>
        </table>
        <PnlNote p={p} />
      </Card>
    </div>
  )
}
const PnlNote = ({ p }: { p: Pnl }) => <Note>{p.basis} Amounts in {p.currency}. Generated {new Date(p.generated_at).toLocaleString()}.</Note>

function AgingTab() {
  const q = useQuery({ queryKey: ['biz-aging'], queryFn: () => api.businessAging(today()) })
  if (q.isLoading) return <Spinner />
  const a = q.data
  if (!a) return <ErrorNote error={q.error} />
  const head = ['Client', 'Not yet due', '1–30 days', '31–60 days', '61–90 days', 'Over 90 days', 'Total']
  return (
    <Card className="overflow-x-auto p-4">
      {a.rows.length === 0 ? <p className="text-sm text-muted">Nothing is owed to you right now.</p> : (
        <table aria-label="Receivables aging" className="w-full min-w-[44rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted">{head.map((h, i) => <th key={h} className={`py-1 ${i > 0 ? 'text-right' : ''}`}>{h}</th>)}</tr></thead>
          <tbody>
            {[...a.rows, ...a.totals].map((r, i) => (
              <tr key={`${r.client_id}-${r.currency}-${i}`} className={`border-b border-border ${r.client_id === 0 ? 'font-semibold' : ''}`}>
                <td className="py-1">{r.client_id === 0 ? `Total (${r.currency})` : r.client_name}</td>
                {[r.current, r.d1_30, r.d31_60, r.d61_90, r.d90_plus, r.total].map((m, j) => <td key={j} className="num text-right">{formatMoney(m)}</td>)}
              </tr>))}
          </tbody>
        </table>
      )}
      <Note>As of {a.as_of}. Days are counted past each invoice’s due date.</Note>
    </Card>
  )
}

function SalesTaxTab({ from, to }: { from: string; to: string }) {
  const q = useQuery({ queryKey: ['biz-stax', from, to], queryFn: () => api.businessSalesTax(from, to, today()) })
  if (q.isLoading) return <Spinner />
  const s = q.data
  if (!s) return <ErrorNote error={q.error} />
  return (
    <div className="space-y-4">
      <Card className="p-4">
        <h2 className="mb-1 font-medium">Currently owed to the tax authority</h2>
        <p className="num text-lg font-semibold">{s.payable.length ? s.payable.map((m) => formatMoney(m)).join(' · ') : '—'}</p>
        <Note>This is the balance of your “Sales tax payable” account. Record each payment to the authority as a transfer from your bank to that account.</Note>
      </Card>
      <Card className="overflow-x-auto p-4">
        <h2 className="mb-2 font-medium">Tax charged on invoices issued {s.from} to {s.to}</h2>
        {s.rows.length === 0 ? <p className="text-sm text-muted">No taxed invoices in this period.</p> : (
          <table aria-label="Sales tax charged" className="w-full min-w-[32rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="py-1">Tax</th><th>Currency</th><th className="text-right">Taxable sales</th><th className="text-right">Tax charged</th><th className="text-right">Invoices</th></tr></thead>
            <tbody>{s.rows.map((r, i) => <tr key={i} className="border-b border-border"><td className="py-1">{r.name} ({r.rate}%)</td><td>{r.currency}</td><td className="num text-right">{formatMoney(r.taxable)}</td><td className="num text-right">{formatMoney(r.tax)}</td><td className="num text-right">{r.invoices}</td></tr>)}</tbody>
          </table>)}
        <Note>Voided invoices are excluded.</Note>
      </Card>
    </div>
  )
}

function OrganiseTab({ from, to }: { from: string; to: string }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const sum = useQuery({ queryKey: ['biz-taxsum', from, to], queryFn: () => api.businessTaxSummary(from, to) })
  const labels = useQuery({ queryKey: ['biz-labels'], queryFn: api.businessTaxLabels })
  const [draft, setDraft] = useState<Record<number, string>>({})
  const known = [...new Set((labels.data ?? []).map((l) => l.label).filter((l): l is string => !!l))]
  const save = useMutation({
    mutationFn: (v: { id: number; label: string }) => api.businessTaxLabelSet(v.id, v.label.trim() || null),
    onSuccess: () => { void qc.invalidateQueries({ queryKey: ['biz-labels'] }); void qc.invalidateQueries({ queryKey: ['biz-taxsum'] }); void qc.invalidateQueries({ queryKey: ['biz-pnl'] }) },
    onError: (e: Error) => toast('error', e.message),
  })
  const s = sum.data
  return (
    <div className="space-y-4">
      <Card className="p-4">
        <h2 className="mb-1 font-medium">Label your categories</h2>
        <p className="mb-3 text-sm text-muted">Give each income or expense category the name your accountant or tax return uses (for example “Office expenses” or “Gross receipts”). The app does not decide what is deductible.</p>
        <datalist id="tax-label-options">{known.map((k) => <option key={k} value={k} />)}</datalist>
        {labels.isLoading ? <Spinner /> : (
          <table aria-label="Category tax labels" className="w-full max-w-2xl text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="py-1">Category</th><th>Type</th><th>Tax label</th></tr></thead>
            <tbody>{(labels.data ?? []).map((l) => (
              <tr key={l.category_id} className="border-b border-border"><td className="py-1">{l.name}</td><td>{l.kind}</td>
                <td><Input aria-label={`Tax label for ${l.name}`} list="tax-label-options" className="h-8" value={draft[l.category_id] ?? l.label ?? ''} onChange={(e) => setDraft({ ...draft, [l.category_id]: e.target.value })}
                  onBlur={() => { const v = draft[l.category_id]; if (v !== undefined && v.trim() !== (l.label ?? '')) save.mutate({ id: l.category_id, label: v }) }} /></td></tr>))}</tbody>
          </table>)}
      </Card>
      {s && (
        <Card className="overflow-x-auto p-4">
          <h2 className="mb-2 font-medium">Summary by tax label, {s.from} to {s.to}</h2>
          {s.missing_rates.length > 0 && <p role="alert" className="mb-2 text-sm text-warn">No exchange rate for {s.missing_rates.join(', ')}; those amounts are left out.</p>}
          <table aria-label="Tax summary" className="w-full min-w-[32rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="py-1">Label</th><th>Categories</th><th className="text-right">Amount</th></tr></thead>
            <tbody>
              {[['Income', s.income] as const, ['Expenses', s.expenses] as const].map(([title, groups]) => (
                <GroupRows key={title} title={title} groups={groups} />))}
              <tr className="border-t border-border font-semibold"><td className="py-2" colSpan={2}>Net (labelled categories only)</td><td className="num text-right">{formatMoney(s.net, { sign: true })}</td></tr>
            </tbody>
          </table>
          {s.unlabeled.length > 0 && (
            <div className="mt-3 rounded-md bg-warnsoft p-3 text-sm text-warn" role="note">
              <b>Not labelled yet:</b> {s.unlabeled.map(([, name, kind, amt]) => `${name} (${kind}, ${formatMoney(amt)})`).join('; ')}. These are not in the net above.
            </div>)}
          <Note>{s.basis}</Note>
        </Card>)}
    </div>
  )
}

function GroupRows({ title, groups }: { title: string; groups: { label: string; categories: [string, Money][]; total: Money }[] }) {
  return (
    <>
      <tr><th scope="rowgroup" colSpan={3} className="pt-2 text-left text-xs uppercase text-muted">{title}</th></tr>
      {groups.length === 0 && <tr><td colSpan={3} className="py-1 text-muted">Nothing labelled.</td></tr>}
      {groups.map((g) => <tr key={g.label} className="border-b border-border"><td className="py-1 font-medium">{g.label}</td><td>{g.categories.map(([n, a]) => `${n} ${formatMoney(a)}`).join(', ')}</td><td className="num text-right">{formatMoney(g.total)}</td></tr>)}
    </>
  )
}

function ExportTab({ from, to }: { from: string; to: string }) {
  const toast = useSession((s) => s.toast)
  const xlsx = useMutation({ mutationFn: () => api.accountantExportXlsx(from, to, today()), onSuccess: (p) => { if (p) toast('success', `Saved ${p}`) }, onError: (e: Error) => toast('error', e.message) })
  const csv = useMutation({ mutationFn: () => api.accountantExportCsv(from, to), onSuccess: (p) => { if (p) toast('success', `Saved ${p}`) }, onError: (e: Error) => toast('error', e.message) })
  return (
    <Card className="max-w-3xl p-4">
      <h2 className="mb-2 font-medium">Send your accountant everything for {from} to {to}</h2>
      <p className="mb-3 text-sm text-muted">One workbook with: a summary, profit and loss by month, the tax-label summary, the full general ledger of business entries, invoices and their payments, who owes you, sales tax, and your client list. Business-marked transactions only; personal ones are never included.</p>
      <div className="flex flex-wrap gap-2">
        <Button variant="primary" disabled={xlsx.isPending} onClick={() => xlsx.mutate()}>Save accountant workbook (.xlsx)…</Button>
        <Button disabled={csv.isPending} onClick={() => csv.mutate()}>Save general ledger (.csv)…</Button>
      </div>
      <Note>Text is written as plain text and never as spreadsheet formulas. Check the “Known gap” lines on the Summary sheet for missing exchange rates.</Note>
      <Badge tone="neutral">Files are saved where you choose; nothing is uploaded.</Badge>
    </Card>
  )
}
