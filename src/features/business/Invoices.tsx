import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, minorToDecimal, parseAmount } from '@/lib/money'
import { isValidIsoDate, today } from '@/lib/dates'
import type { DraftInput, InvoiceDetail, InvoiceLineInput, InvoiceRow, InvoiceStatus, Money } from '@/lib/types'
import { Badge, Button, Card, ConfirmDialog, Dialog, ErrorNote, Field, Input, Select, Spinner, Textarea } from '@/components/ui'
import { useSession } from '@/stores/session'

const STATUS_TONE: Record<InvoiceStatus, 'neutral' | 'info' | 'warn' | 'good' | 'bad'> = { draft: 'neutral', unpaid: 'info', partial: 'warn', paid: 'good', void: 'bad' }
const STATUS_LABEL: Record<InvoiceStatus, string> = { draft: 'Draft', unpaid: 'Unpaid', partial: 'Part paid', paid: 'Paid', void: 'Void' }
const QTY_RE = /^\d+(\.\d{1,4})?$/
const dec = (m: Money) => minorToDecimal(m.minor, exponentOf(m.currency))

function refreshAll(qc: ReturnType<typeof useQueryClient>) {
  for (const k of ['invoices', 'invoice', 'business-overview', 'accounts', 'dashboard', 'nw-history']) void qc.invalidateQueries({ queryKey: [k] })
}

export function Invoices() {
  const [status, setStatus] = useState('')
  const [clientId, setClientId] = useState('')
  const [editor, setEditor] = useState<{ id: number | null } | null>(null)
  const [viewId, setViewId] = useState<number | null>(null)
  const clients = useQuery({ queryKey: ['clients', true], queryFn: () => api.clients(true) })
  const list = useQuery({ queryKey: ['invoices', status, clientId], queryFn: () => api.invoices({ status: status || null, client_id: clientId ? Number(clientId) : null }, today()) })
  const rows = list.data ?? []
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-1 flex items-center gap-3"><h1 className="text-xl font-semibold">Invoices</h1>
        <Button variant="primary" onClick={() => setEditor({ id: null })}><Plus size={16} /> New invoice</Button></div>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        A draft is only a document. Issuing an invoice numbers it and records it in your books: income is counted when it is issued, and sales tax you collect is tracked as money you owe.
        Record customer payments here (not as separate income) so the same money is never counted twice.
      </p>
      <div className="mb-3 flex flex-wrap items-end gap-3">
        <Field label="Show"><Select value={status} onChange={(e) => setStatus(e.target.value)}>
          <option value="">All invoices</option><option value="draft">Drafts</option><option value="open">Open (unpaid or part paid)</option><option value="overdue">Overdue</option><option value="paid">Paid</option><option value="void">Void</option></Select></Field>
        <Field label="Client"><Select value={clientId} onChange={(e) => setClientId(e.target.value)}>
          <option value="">All clients</option>{(clients.data ?? []).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
      </div>
      {list.isLoading ? <Spinner /> : rows.length === 0 ? <Card className="p-6 text-sm text-muted">No invoices here yet. Create one with “New invoice”.</Card> : (
        <Card className="overflow-x-auto">
          <table aria-label="Invoices" className="w-full min-w-[48rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-2">Number</th><th>Client</th><th>Issued</th><th>Due</th><th className="text-right">Total</th><th className="text-right">Balance</th><th>Status</th><th><span className="sr-only">Actions</span></th></tr></thead>
            <tbody>{rows.map((r) => <Row key={r.id} r={r} onOpen={() => setViewId(r.id)} />)}</tbody>
          </table>
        </Card>
      )}
      {editor && <EditorLoader id={editor.id} onClose={() => setEditor(null)} onSaved={(id) => { setEditor(null); setViewId(id) }} />}
      {viewId !== null && <DetailDialog id={viewId} onClose={() => setViewId(null)} onEdit={() => { setEditor({ id: viewId }); setViewId(null) }} />}
    </div>
  )
}

function Row({ r, onOpen }: { r: InvoiceRow; onOpen: () => void }) {
  return (
    <tr className="border-b border-border">
      <td className="p-2 font-medium">{r.number ?? 'Draft'}</td><td>{r.client_name}</td><td>{r.issue_date}</td><td>{r.due_date}</td>
      <td className="num text-right">{formatMoney(r.total)}</td><td className="num text-right">{r.status === 'draft' || r.status === 'void' ? '—' : formatMoney(r.balance)}</td>
      <td><Badge tone={STATUS_TONE[r.status]}>{STATUS_LABEL[r.status]}</Badge>{r.overdue && <> <Badge tone="bad">{r.days_overdue} days overdue</Badge></>}</td>
      <td className="p-2 text-right"><Button size="sm" onClick={onOpen} aria-label={`Open invoice ${r.number ?? 'draft for ' + r.client_name}`}>Open</Button></td>
    </tr>
  )
}

// ------------------------------------------------------------------ editor

interface LineForm { description: string; qty: string; price: string; taxRate: string; category: string }
const blankLine = (): LineForm => ({ description: '', qty: '1', price: '', taxRate: '', category: '' })

function EditorLoader({ id, onClose, onSaved }: { id: number | null; onClose: () => void; onSaved: (id: number) => void }) {
  const detail = useQuery({ queryKey: ['invoice', id], queryFn: () => api.invoice(id as number, today()), enabled: id !== null })
  if (id !== null && !detail.data) return null
  return <EditorForm id={id} detail={detail.data ?? null} onClose={onClose} onSaved={onSaved} />
}

function EditorForm({ id, detail, onClose, onSaved }: { id: number | null; detail: InvoiceDetail | null; onClose: () => void; onSaved: (id: number) => void }) {
  const qc = useQueryClient()
  const workspace = useSession((s) => s.workspace)
  const clients = useQuery({ queryKey: ['clients', false], queryFn: () => api.clients(false) })
  const rates = useQuery({ queryKey: ['tax-rates', false], queryFn: () => api.taxRates(false) })
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const currencies = useQuery({ queryKey: ['currencies'], queryFn: api.currencies })
  const income = (cats.data ?? []).filter((c) => c.kind === 'income' && !c.is_archived)
  const [clientId, setClientId] = useState(detail ? String(detail.client_id) : '')
  const [currency, setCurrency] = useState(detail?.currency ?? workspace?.reporting_currency ?? 'USD')
  const [issue, setIssue] = useState(detail?.issue_date ?? today())
  const [due, setDue] = useState(detail?.due_date ?? '')
  const [notes, setNotes] = useState(detail?.notes ?? '')
  const [lines, setLines] = useState<LineForm[]>(detail ? detail.lines.map((l) => ({ description: l.description, qty: l.quantity, price: dec(l.unit_price), taxRate: l.tax_rate ?? '', category: l.category_id ? String(l.category_id) : '' })) : [blankLine()])
  const setLine = (i: number, p: Partial<LineForm>) => setLines(lines.map((l, j) => (j === i ? { ...l, ...p } : l)))
  const rateOptions = useMemo(() => {
    const base = (rates.data ?? []).map((r) => ({ value: r.rate, label: `${r.name} (${r.rate}%)` }))
    for (const l of lines) if (l.taxRate && !base.some((b) => b.value === l.taxRate)) base.push({ value: l.taxRate, label: `Tax ${l.taxRate}%` })
    return base
  }, [rates.data, lines])

  const { input, problem } = useMemo(() => {
    if (!clientId) return { input: null, problem: 'Choose a client.' }
    if (!isValidIsoDate(issue)) return { input: null, problem: 'Enter a valid issue date.' }
    if (due && (!isValidIsoDate(due) || due < issue)) return { input: null, problem: 'The due date must be a valid date on or after the issue date.' }
    const out: InvoiceLineInput[] = []
    for (const [i, l] of lines.entries()) {
      const n = i + 1
      if (!l.description.trim()) return { input: null, problem: `Line ${n}: add a description.` }
      if (!QTY_RE.test(l.qty) || Number(l.qty) <= 0) return { input: null, problem: `Line ${n}: quantity must be a positive number (up to 4 decimals).` }
      const price = parseAmount(l.price, currency)
      if (!price) return { input: null, problem: `Line ${n}: enter a price like 150.00 (a negative price makes a discount).` }
      const r = rateOptions.find((o) => o.value === l.taxRate)
      out.push({ description: l.description.trim(), quantity: l.qty, unit_price: price, tax_rate: l.taxRate || null, tax_name: r ? r.label.replace(/ \(.*/, '') : null, category_id: l.category ? Number(l.category) : null })
    }
    const draft: DraftInput = { client_id: Number(clientId), currency, issue_date: issue, due_date: due || null, notes, lines: out }
    return { input: draft, problem: null }
  }, [clientId, currency, issue, due, notes, lines, rateOptions])

  const totals = useQuery({ queryKey: ['invoice-totals', JSON.stringify(input?.lines), currency], queryFn: () => api.invoiceTotals(currency, (input as DraftInput).lines), enabled: input !== null, retry: false })
  const save = useMutation({
    mutationFn: async () => {
      if (id === null) return api.invoiceDraftCreate(input as DraftInput)
      await api.invoiceDraftUpdate(id, input as DraftInput)
      return id
    },
    onSuccess: (newId) => { refreshAll(qc); onSaved(newId) },
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={id === null ? 'New invoice' : 'Edit draft'} description="Totals are calculated exactly: tax is worked out per rate on the total of the lines it applies to.">
      <div className="grid gap-3 sm:grid-cols-4">
        <Field label="Client" className="sm:col-span-2"><Select value={clientId} onChange={(e) => { setClientId(e.target.value); const c = clients.data?.find((x) => x.id === Number(e.target.value)); if (c?.currency && id === null) setCurrency(c.currency) }}>
          <option value="">Choose…</option>{(clients.data ?? []).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
        <Field label="Currency"><Select value={currency} onChange={(e) => setCurrency(e.target.value)}>{(currencies.data ?? [{ code: currency, exponent: 2 }]).map((c) => <option key={c.code} value={c.code}>{c.code}</option>)}</Select></Field>
        <Field label="Issue date"><Input type="date" value={issue} onChange={(e) => setIssue(e.target.value)} /></Field>
        <Field label="Due date" hint="Empty = from payment terms"><Input type="date" value={due} onChange={(e) => setDue(e.target.value)} /></Field>
      </div>
      <div className="mt-3 overflow-x-auto">
        <table aria-label="Invoice lines" className="w-full min-w-[44rem] text-sm">
          <thead><tr className="text-left text-xs text-muted"><th className="py-1">Description</th><th>Qty</th><th>Unit price</th><th>Tax</th><th>Income category</th><th><span className="sr-only">Remove</span></th></tr></thead>
          <tbody>{lines.map((l, i) => (
            <tr key={i}>
              <td className="pr-1"><Input aria-label={`Description, line ${i + 1}`} value={l.description} onChange={(e) => setLine(i, { description: e.target.value })} /></td>
              <td className="pr-1"><Input aria-label={`Quantity, line ${i + 1}`} className="w-20" inputMode="decimal" value={l.qty} onChange={(e) => setLine(i, { qty: e.target.value })} /></td>
              <td className="pr-1"><Input aria-label={`Unit price, line ${i + 1}`} className="w-28" inputMode="decimal" value={l.price} onChange={(e) => setLine(i, { price: e.target.value })} /></td>
              <td className="pr-1"><Select aria-label={`Tax, line ${i + 1}`} className="w-36" value={l.taxRate} onChange={(e) => setLine(i, { taxRate: e.target.value })}><option value="">No tax</option>{rateOptions.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}</Select></td>
              <td className="pr-1"><Select aria-label={`Category, line ${i + 1}`} className="w-40" value={l.category} onChange={(e) => setLine(i, { category: e.target.value })}><option value="">Uncategorized income</option>{income.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></td>
              <td>{lines.length > 1 && <Button size="icon" variant="ghost" aria-label={`Remove line ${i + 1}`} onClick={() => setLines(lines.filter((_, j) => j !== i))}><Trash2 size={14} /></Button>}</td>
            </tr>))}</tbody>
        </table>
        <Button className="mt-2" size="sm" onClick={() => setLines([...lines, blankLine()])}><Plus size={14} /> Add line</Button>
      </div>
      <Field label="Notes (printed on the invoice)" className="mt-3"><Textarea rows={2} value={notes} onChange={(e) => setNotes(e.target.value)} /></Field>
      {problem ? <p className="mt-3 text-sm text-muted" role="status">{problem}</p> : totals.data ? <TotalsBlock t={totals.data} /> : totals.error ? <ErrorNote error={totals.error} /> : <Spinner />}
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!input || !totals.data || save.isPending} onClick={() => save.mutate()}>Save draft</Button></div>
    </Dialog>
  )
}

function TotalsBlock({ t }: { t: { subtotal: Money; tax_lines: { name: string; rate: string; tax: Money }[]; total: Money } }) {
  return (
    <dl className="mt-3 ml-auto w-64 text-sm" aria-label="Invoice totals">
      <div className="flex justify-between"><dt>Subtotal</dt><dd className="num">{formatMoney(t.subtotal)}</dd></div>
      {t.tax_lines.map((x) => <div key={x.rate} className="flex justify-between"><dt>{x.name} ({x.rate}%)</dt><dd className="num">{formatMoney(x.tax)}</dd></div>)}
      <div className="flex justify-between border-t border-border pt-1 font-semibold"><dt>Total</dt><dd className="num">{formatMoney(t.total)}</dd></div>
    </dl>
  )
}

// ------------------------------------------------------------------ detail

function DetailDialog({ id, onClose, onEdit }: { id: number; onClose: () => void; onEdit: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['invoice', id], queryFn: () => api.invoice(id, today()) })
  const [paying, setPaying] = useState(false)
  const [voiding, setVoiding] = useState(false)
  const [reason, setReason] = useState('')
  const [confirmDel, setConfirmDel] = useState(false)
  const [voidPay, setVoidPay] = useState<number | null>(null)
  const [payReason, setPayReason] = useState('')
  const d = q.data
  const done = (msg: string) => { toast('success', msg); refreshAll(qc) }
  const fail = (e: Error) => toast('error', e.message)
  const issue = useMutation({ mutationFn: () => api.invoiceIssue(id, today()), onSuccess: (r) => done(`Issued ${r.number}`), onError: fail })
  const del = useMutation({ mutationFn: () => api.invoiceDraftDelete(id), onSuccess: () => { done('Draft deleted'); onClose() }, onError: fail })
  const voidInv = useMutation({ mutationFn: () => api.invoiceVoid(id, reason, today()), onSuccess: () => { done('Invoice voided; its entry was reversed'); setVoiding(false); setReason('') }, onError: fail })
  const voidPayment = useMutation({ mutationFn: () => api.invoicePaymentVoid(voidPay as number, payReason, today()), onSuccess: () => { done('Payment voided'); setVoidPay(null); setPayReason('') }, onError: fail })
  const exp = useMutation({ mutationFn: () => api.invoiceExportHtml(id, today()), onSuccess: (p) => { if (p) toast('success', `Saved ${p}`) }, onError: fail })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={d ? `Invoice ${d.number ?? '(draft)'} · ${d.client_name}` : 'Invoice'} description={d ? `Issued ${d.issue_date}, due ${d.due_date}` : undefined}>
      {!d ? <Spinner /> : (
        <div className="space-y-3">
          <p><Badge tone={STATUS_TONE[d.status]}>{STATUS_LABEL[d.status]}</Badge> {d.overdue && <Badge tone="bad">{d.days_overdue} days overdue</Badge>} {d.status === 'void' && d.void_reason && <span className="text-sm text-muted">Reason: {d.void_reason}</span>}</p>
          <div className="overflow-x-auto"><table aria-label="Invoice items" className="w-full min-w-[36rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="py-1">Description</th><th className="text-right">Qty</th><th className="text-right">Unit price</th><th className="text-right">Tax</th><th className="text-right">Amount</th></tr></thead>
            <tbody>{d.lines.map((l) => <tr key={l.position} className="border-b border-border"><td className="py-1">{l.description}{l.category_name && <span className="text-xs text-muted"> · {l.category_name}</span>}</td><td className="num text-right">{l.quantity}</td><td className="num text-right">{formatMoney(l.unit_price)}</td><td className="text-right">{l.tax_rate ? `${l.tax_rate}%` : ''}</td><td className="num text-right">{formatMoney(l.net)}</td></tr>)}</tbody></table></div>
          <TotalsBlock t={d} />
          {d.status !== 'draft' && d.status !== 'void' && <p className="ml-auto w-64 text-sm"><span className="flex justify-between"><span>Paid</span><span className="num">{formatMoney(d.paid)}</span></span><span className="flex justify-between font-semibold"><span>Balance due</span><span className="num">{formatMoney(d.balance)}</span></span></p>}
          {d.payments.length > 0 && (
            <div><h3 className="mb-1 text-sm font-medium">Payments</h3>
              <table aria-label="Payments" className="w-full text-sm"><thead><tr className="text-left text-xs text-muted"><th className="py-1">Date</th><th className="text-right">Amount</th><th className="text-right">Fee</th><th>Received in</th><th><span className="sr-only">Actions</span></th></tr></thead>
                <tbody>{d.payments.map((p) => <tr key={p.id} className={`border-t border-border ${p.voided ? 'text-muted' : ''}`}><td className="py-1">{p.date}</td><td className="num text-right">{formatMoney(p.amount)}</td><td className="num text-right">{p.fee.minor === '0' ? '' : formatMoney(p.fee)}</td><td>{p.account_name} {p.voided && <Badge tone="neutral">voided</Badge>}</td><td className="text-right">{!p.voided && <Button size="sm" variant="ghost" onClick={() => setVoidPay(p.id)}>Void</Button>}</td></tr>)}</tbody></table>
              {voidPay !== null && <div className="mt-2 flex items-end gap-2"><Field label="Reason for voiding this payment" className="flex-1"><Input value={payReason} onChange={(e) => setPayReason(e.target.value)} /></Field><Button variant="danger" disabled={!payReason.trim() || voidPayment.isPending} onClick={() => voidPayment.mutate()}>Void payment</Button><Button onClick={() => setVoidPay(null)}>Cancel</Button></div>}
            </div>)}
          {voiding && <div className="flex items-end gap-2"><Field label="Reason for voiding this invoice" className="flex-1"><Input value={reason} onChange={(e) => setReason(e.target.value)} /></Field><Button variant="danger" disabled={!reason.trim() || voidInv.isPending} onClick={() => voidInv.mutate()}>Void invoice</Button><Button onClick={() => setVoiding(false)}>Cancel</Button></div>}
          <div className="flex flex-wrap justify-end gap-2">
            {d.status === 'draft' && <><Button variant="ghost" onClick={() => setConfirmDel(true)}>Delete draft</Button><Button onClick={onEdit}>Edit draft</Button><Button variant="primary" disabled={issue.isPending} onClick={() => issue.mutate()}>Issue invoice</Button></>}
            {(d.status === 'unpaid' || d.status === 'partial') && <><Button onClick={() => setVoiding(true)}>Void invoice…</Button><Button variant="primary" onClick={() => setPaying(true)}>Record payment</Button></>}
            {d.status !== 'draft' && <Button disabled={exp.isPending} onClick={() => exp.mutate()}>Save printable copy…</Button>}
          </div>
          <ConfirmDialog open={confirmDel} danger busy={del.isPending} title="Delete this draft?" description="Drafts are not in your books, so nothing else changes." confirmLabel="Delete draft" onCancel={() => setConfirmDel(false)} onConfirm={() => del.mutate()} />
          {paying && <PaymentDialog d={d} onClose={() => setPaying(false)} onDone={() => { setPaying(false); done('Payment recorded') }} />}
        </div>
      )}
    </Dialog>
  )
}

function PaymentDialog({ d, onClose, onDone }: { d: InvoiceDetail; onClose: () => void; onDone: () => void }) {
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const accounts = (overview.data?.accounts ?? []).filter((a) => a.kind === 'asset' && !a.is_system && !a.is_archived && a.currency === d.currency)
  const [date, setDate] = useState(() => (today() < d.issue_date ? d.issue_date : today()))
  const [amount, setAmount] = useState(dec(d.balance))
  const [acct, setAcct] = useState('')
  const [fee, setFee] = useState('')
  const [note, setNote] = useState('')
  const amt = parseAmount(amount, d.currency)
  const feeM = fee.trim() ? parseAmount(fee, d.currency) : { currency: d.currency, minor: '0' }
  const problem = !isValidIsoDate(date) || date < d.issue_date ? `The date must be on or after ${d.issue_date}.` : !amt || BigInt(amt.minor) <= 0n ? 'Enter the amount received.' : BigInt(amt.minor) > BigInt(d.balance.minor) ? `That is more than the ${formatMoney(d.balance)} still owed.` : !feeM || feeM.minor.startsWith('-') || BigInt(feeM.minor) >= BigInt(amt.minor) ? 'A fee must be less than the payment.' : !(acct || accounts[0]) ? `You need an open account in ${d.currency} to receive the money.` : null
  const save = useMutation({
    mutationFn: () => api.invoicePayment({ invoice_id: d.id, date, amount: amt as Money, account_id: Number(acct || accounts[0]?.id), fee: feeM && feeM.minor !== '0' ? feeM : null, note }, today()),
    onSuccess: onDone,
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} title={`Record payment: ${d.number}`} description="This reduces what the client owes. It is not counted as income again.">
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Date received"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label={`Amount (${d.currency})`}><Input inputMode="decimal" value={amount} onChange={(e) => setAmount(e.target.value)} /></Field>
        <Field label="Received into" className="sm:col-span-2"><Select value={acct || String(accounts[0]?.id ?? '')} onChange={(e) => setAcct(e.target.value)}>{accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
        <Field label="Fee taken out (optional)" hint="Card or bank fee, recorded as an expense"><Input inputMode="decimal" value={fee} onChange={(e) => setFee(e.target.value)} /></Field>
        <Field label="Note"><Input value={note} onChange={(e) => setNote(e.target.value)} /></Field>
      </div>
      {problem && <p role="status" className="mt-2 text-xs text-muted">{problem}</p>}
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!!problem || save.isPending} onClick={() => save.mutate()}>Record payment</Button></div>
    </Dialog>
  )
}

