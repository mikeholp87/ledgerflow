import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { formatMoney } from '@/lib/money'
import { today } from '@/lib/dates'
import type { BusinessProfile, Money } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Spinner, Textarea } from '@/components/ui'
import { useSession } from '@/stores/session'

const list = (ms: Money[]) => (ms.length === 0 ? '—' : ms.map((m) => formatMoney(m)).join(' · '))

export function BusinessHome() {
  const go = useSession((s) => s.go)
  const [profileOpen, setProfileOpen] = useState(false)
  const [ratesOpen, setRatesOpen] = useState(false)
  const ov = useQuery({ queryKey: ['business-overview'], queryFn: () => api.businessOverview(today()) })
  const profile = useQuery({ queryKey: ['business-profile'], queryFn: api.businessProfile })
  const o = ov.data
  const needsProfile = profile.data && !profile.data.legal_name.trim()
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Business Overview</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        Invoices, clients and business profit for this set of books. Mark a transaction “business” when you record it and it appears here; invoices are business automatically.
        A separate company should have its own vault.
      </p>
      <div className="mb-4 flex flex-wrap gap-2">
        <Button variant="primary" onClick={() => go('invoices')}>Invoices</Button>
        <Button onClick={() => go('clients')}>Clients</Button>
        <Button onClick={() => go('bizreports')}>Reports and exports</Button>
        <Button onClick={() => setProfileOpen(true)}>Business profile</Button>
        <Button onClick={() => setRatesOpen(true)}>Tax rates</Button>
      </div>
      {needsProfile && <p role="note" className="mb-4 rounded-md bg-warnsoft px-3 py-2 text-sm text-warn">Add your business name, address and payment details in the business profile so your invoices look right.</p>}
      {ov.isLoading ? <Spinner /> : <ErrorNote error={ov.error} />}
      {o && (
        <div className="space-y-4">
          {o.missing_rates.length > 0 && <p role="alert" className="text-sm text-warn">No exchange rate for {o.missing_rates.join(', ')}; those amounts are left out of the totals.</p>}
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Tile label={`Income, ${o.fiscal_year.label}`} value={formatMoney(o.ytd_income)} />
            <Tile label={`Expenses, ${o.fiscal_year.label}`} value={formatMoney(o.ytd_expenses)} />
            <Tile label={`Profit, ${o.fiscal_year.label}`} value={formatMoney(o.ytd_profit, { sign: true })} bad={o.ytd_profit.minor.startsWith('-')} />
            <Tile label="Profit this month" value={formatMoney(o.month_profit, { sign: true })} sub={`${formatMoney(o.month_income)} in, ${formatMoney(o.month_expenses)} out`} bad={o.month_profit.minor.startsWith('-')} />
            <Tile label="Clients owe you" value={list(o.receivable)} sub={`${o.open_count} open invoice${o.open_count === 1 ? '' : 's'}`} />
            <Tile label="Overdue" value={list(o.overdue)} sub={`${o.overdue_count} overdue invoice${o.overdue_count === 1 ? '' : 's'}`} bad={o.overdue_count > 0} />
            <Tile label="Sales tax you owe" value={list(o.sales_tax_payable)} sub="collected on invoices, not yet paid out" />
            <Tile label="Draft invoices" value={String(o.draft_count)} sub="not yet sent or counted" />
          </div>
          <Card className="p-4">
            <h2 className="mb-2 font-medium">Top clients, {o.fiscal_year.label}</h2>
            {o.top_clients.length === 0 ? <p className="text-sm text-muted">No invoices issued this year yet.</p> : (
              <table aria-label="Top clients" className="w-full max-w-lg text-sm"><thead><tr className="text-left text-xs text-muted"><th className="py-1">Client</th><th className="text-right">Invoiced</th></tr></thead>
                <tbody>{o.top_clients.map((c) => <tr key={c.client_id} className="border-t border-border"><td className="py-1">{c.name}</td><td className="num text-right">{formatMoney(c.invoiced)}</td></tr>)}</tbody></table>
            )}
          </Card>
        </div>
      )}
      {profileOpen && profile.data && <ProfileDialog initial={profile.data} onClose={() => setProfileOpen(false)} />}
      {ratesOpen && <RatesDialog onClose={() => setRatesOpen(false)} />}
    </div>
  )
}

function Tile({ label, value, sub, bad }: { label: string; value: string; sub?: string; bad?: boolean }) {
  return <Card className="p-3"><div className="text-xs text-muted">{label}</div><div className={`num text-lg font-semibold ${bad ? 'text-danger' : ''}`}>{value}</div>{sub && <div className="text-xs text-muted">{sub}</div>}</Card>
}

function ProfileDialog({ initial, onClose }: { initial: BusinessProfile; onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const [p, setP] = useState(initial)
  const [next, setNext] = useState(String(initial.invoice_next_number))
  const [terms, setTerms] = useState(String(initial.default_terms_days))
  const set = (k: keyof BusinessProfile) => (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setP({ ...p, [k]: e.target.value })
  const ok = /^[1-9]\d{0,8}$/.test(next) && /^\d{1,3}$/.test(terms) && Number(terms) <= 365
  const save = useMutation({
    mutationFn: () => api.businessProfileSet({ ...p, invoice_next_number: Number(next), default_terms_days: Number(terms) }),
    onSuccess: () => { toast('success', 'Business profile saved'); void qc.invalidateQueries({ queryKey: ['business-profile'] }); onClose() },
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title="Business profile" description="Shown on your invoices. Numbers are never reused, even after voiding.">
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Business name" className="sm:col-span-2"><Input value={p.legal_name} onChange={set('legal_name')} /></Field>
        <Field label="Address" className="sm:col-span-2"><Textarea rows={3} value={p.address} onChange={set('address')} /></Field>
        <Field label="Tax ID"><Input value={p.tax_id} onChange={set('tax_id')} /></Field>
        <Field label="Email"><Input type="email" value={p.email} onChange={set('email')} /></Field>
        <Field label="Phone"><Input value={p.phone} onChange={set('phone')} /></Field>
        <Field label="Default payment terms (days)"><Input inputMode="numeric" value={terms} onChange={(e) => setTerms(e.target.value)} /></Field>
        <Field label="Invoice number prefix" hint="No spaces or slashes"><Input value={p.invoice_prefix} onChange={set('invoice_prefix')} /></Field>
        <Field label="Next invoice number"><Input inputMode="numeric" value={next} onChange={(e) => setNext(e.target.value)} /></Field>
        <Field label="How to pay (printed on invoices)" className="sm:col-span-2"><Textarea rows={3} value={p.payment_instructions} onChange={set('payment_instructions')} /></Field>
        <Field label="Footer note" className="sm:col-span-2"><Input value={p.footer_note} onChange={set('footer_note')} /></Field>
      </div>
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!ok || save.isPending} onClick={() => save.mutate()}>Save profile</Button></div>
    </Dialog>
  )
}

function RatesDialog({ onClose }: { onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const rates = useQuery({ queryKey: ['tax-rates', true], queryFn: () => api.taxRates(true) })
  const [name, setName] = useState('')
  const [rate, setRate] = useState('')
  const rateOk = /^\d{1,3}(\.\d{1,4})?$/.test(rate) && Number(rate) <= 100
  const refresh = () => void qc.invalidateQueries({ queryKey: ['tax-rates'] })
  const add = useMutation({ mutationFn: () => api.taxRateCreate(name, rate), onSuccess: () => { setName(''); setRate(''); refresh() }, onError: (e: Error) => toast('error', e.message) })
  const arch = useMutation({ mutationFn: (v: { id: number; archived: boolean }) => api.taxRateArchive(v.id, v.archived), onSuccess: refresh, onError: (e: Error) => toast('error', e.message) })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} title="Tax rates" description="Sales tax or VAT rates you can pick on invoice lines. Issued invoices keep the rate they were issued with.">
      <ul aria-label="Tax rates" className="mb-3 text-sm">{(rates.data ?? []).map((r) => (
        <li key={r.id} className={`flex items-center gap-2 border-b border-border py-1 ${r.archived ? 'text-muted' : ''}`}><span className="flex-1">{r.name} · {r.rate}%</span>{r.archived && <Badge tone="neutral">archived</Badge>}
          <Button size="sm" variant="ghost" onClick={() => arch.mutate({ id: r.id, archived: !r.archived })}>{r.archived ? 'Restore' : 'Archive'}</Button></li>))}
        {(rates.data ?? []).length === 0 && <li className="text-muted">No tax rates yet.</li>}</ul>
      <div className="flex items-end gap-2">
        <Field label="Name" className="flex-1"><Input value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. VAT" /></Field>
        <Field label="Rate (%)" error={rate && !rateOk ? '0–100, up to 4 decimals' : null}><Input className="w-24" inputMode="decimal" value={rate} onChange={(e) => setRate(e.target.value)} /></Field>
        <Button disabled={!name.trim() || !rateOk || add.isPending} onClick={() => add.mutate()}>Add</Button>
      </div>
    </Dialog>
  )
}
