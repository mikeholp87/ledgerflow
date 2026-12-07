import { useEffect, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CheckCircle2, History, RotateCcw } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, isNegative, isZero, minorToDecimal, parseAmount } from '@/lib/money'
import { isValidIsoDate, today } from '@/lib/dates'
import type { Reconciliation } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

export function Reconcile() {
  const { accountId, go } = useSession()
  const accounts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const list = accounts.data?.accounts ?? []
  const current = list.find((a) => a.id === accountId) ?? list[0]
  const status = useQuery({ queryKey: ['recon-status', today()], queryFn: () => api.reconStatus(today()) })
  const session = useQuery({ queryKey: ['recon-open', current?.id], enabled: !!current, queryFn: () => api.reconOpenSession(current!.id) })
  const history = useQuery({ queryKey: ['recon-history', current?.id], enabled: !!current, queryFn: () => api.reconHistory(current!.id) })
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-1 flex flex-wrap items-center gap-3">
        <h1 className="text-xl font-semibold">Reconciliation</h1>
        <Select aria-label="Account" className="w-64" value={current?.id ?? ''} onChange={(e) => go('reconcile', { accountId: Number(e.target.value) })}>
          {list.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}
        </Select>
      </div>
      <p className="mb-4 max-w-3xl text-sm text-muted">Match your records to a bank or card statement. When the difference is exactly zero, the matched transactions are locked as reconciled. A difference can only be closed with a visible, documented adjustment — never a hidden one.</p>
      {(status.data ?? []).filter((s) => s.needs_attention).length > 0 && (
        <p className="mb-4 rounded-md bg-warnsoft px-3 py-2 text-sm text-warn">Needs attention: {(status.data ?? []).filter((s) => s.needs_attention).map((s) => s.account_name).join(', ')} {(status.data ?? []).filter((s) => s.needs_attention).length === 1 ? 'has' : 'have'} unreconciled activity older than 45 days.</p>
      )}
      {!current && <p className="text-muted">Add an account first.</p>}
      {current && (session.isLoading ? <Spinner /> : session.data ? <Session id={session.data} /> : <Start accountId={current.id} last={(history.data ?? []).find((h) => h.status === 'completed')} liability={current.kind === 'liability'} currency={current.currency ?? 'USD'} />)}
      {current && <History_ rows={history.data ?? []} />}
    </div>
  )
}

function Start({ accountId, last, liability, currency }: { accountId: number; last?: Reconciliation; liability: boolean; currency: string }) {
  const qc = useQueryClient()
  const [date, setDate] = useState(today()); const [open, setOpen] = useState(''); const [close, setClose] = useState('')
  useEffect(() => { setOpen(last ? minorToDecimal(last.closing.minor, exponentOf(currency)) : '0.00') }, [last, currency])
  const o = parseAmount(open, currency), c = parseAmount(close, currency)
  const m = useMutation({ mutationFn: () => api.reconStart(accountId, date, o!, c!), onSuccess: () => void qc.invalidateQueries({ queryKey: ['recon-open'] }) })
  const bad = !isValidIsoDate(date) || !o || !c
  return (
    <Card className="mb-6 max-w-2xl p-5">
      <h2 className="mb-3 font-medium">Start a reconciliation</h2>
      <form className="grid gap-3 sm:grid-cols-3" onSubmit={(e) => { e.preventDefault(); if (!bad) m.mutate() }}>
        <Field label="Statement date"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label={`Opening balance (${currency})`} hint={last ? `Last reconciled: ${formatMoney(last.closing)}` : 'First time: usually 0 or the statement’s opening balance.'}><Input inputMode="decimal" className="num text-right" value={open} onChange={(e) => setOpen(e.target.value)} /></Field>
        <Field label={`Closing balance (${currency})`} hint={liability ? 'Enter the amount owed on the statement.' : 'The ending balance on the statement.'}><Input inputMode="decimal" className="num text-right" value={close} onChange={(e) => setClose(e.target.value)} autoFocus /></Field>
        <div className="sm:col-span-3"><ErrorNote error={m.error} /><Button variant="primary" type="submit" disabled={bad || m.isPending}>Start</Button></div>
      </form>
    </Card>
  )
}

function Session({ id }: { id: number }) {
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const q = useQuery({ queryKey: ['recon', id], queryFn: () => api.reconView(id) })
  const [adjusting, setAdjusting] = useState(false); const [note, setNote] = useState('')
  const refresh = () => { void qc.invalidateQueries({ queryKey: ['recon', id] }) }
  const sel = useMutation({ mutationFn: (a: { ids: number[]; on: boolean }) => api.reconSelect(id, a.ids, a.on), onSuccess: refresh, onError: (e: Error) => toast('error', e.message) })
  const done = useMutation({
    mutationFn: () => api.reconComplete(id, adjusting ? note : null),
    onSuccess: () => { toast('success', 'Reconciliation complete. Matched transactions are now protected.'); void qc.invalidateQueries() },
  })
  const cancel = useMutation({ mutationFn: () => api.reconCancel(id), onSuccess: () => void qc.invalidateQueries() })
  const v = q.data
  if (!v) return <Spinner />
  const s = v.summary, r = v.reconciliation
  const zero = isZero(s.difference)
  const ids = v.candidates.map((c) => c.posting_id)
  return (
    <div className="mb-6 space-y-4">
      <Card className="p-4">
        <div className="mb-3 flex flex-wrap items-center gap-3"><h2 className="font-medium">Statement of {r.statement_date}</h2><Badge tone="info">in progress</Badge>{!s.opening_matches && <Badge tone="warn">Opening balance differs from your reconciled balance ({formatMoney(s.reconciled_balance)})</Badge>}</div>
        <dl className="grid gap-x-8 gap-y-1 text-sm sm:grid-cols-2 lg:grid-cols-3">
          <div className="flex justify-between"><dt className="text-muted">Statement ending balance</dt><dd className="num">{formatMoney(s.statement_closing)}</dd></div>
          <div className="flex justify-between"><dt className="text-muted">Calculated from selected items</dt><dd className="num">{formatMoney(s.calculated_balance)}</dd></div>
          <div className="flex justify-between font-semibold"><dt>Difference</dt><dd className={`num ${zero ? 'text-accent' : 'text-danger'}`}>{zero ? '✓ ' : '▲ '}{formatMoney(s.difference)}</dd></div>
          <div className="flex justify-between"><dt className="text-muted">Outstanding deposits</dt><dd className="num">{formatMoney(s.outstanding_deposits)}</dd></div>
          <div className="flex justify-between"><dt className="text-muted">Outstanding payments</dt><dd className="num">{formatMoney(s.outstanding_payments)}</dd></div>
          <div className="flex justify-between"><dt className="text-muted">Selected</dt><dd className="num">{s.selected_count} of {v.candidates.length}</dd></div>
        </dl>
        {!zero && <p className="mt-3 text-sm text-muted">Tick every item that appears on the statement. If the difference isn’t zero, look for a missing or wrong transaction first.</p>}
        {!zero && adjusting && <div className="mt-3 max-w-lg"><Field label="Document the adjustment" hint={`A visible adjustment entry of ${formatMoney(s.difference)} will be recorded on ${r.statement_date}.`}><Input value={note} onChange={(e) => setNote(e.target.value)} placeholder="e.g. Bank fee not yet entered" autoFocus /></Field></div>}
        <ErrorNote error={done.error} />
        <div className="mt-3 flex flex-wrap gap-2">
          <Button variant="primary" disabled={(!zero && (!adjusting || !note.trim())) || done.isPending} onClick={() => done.mutate()}><CheckCircle2 size={14} /> {zero ? 'Complete reconciliation' : adjusting ? 'Complete with adjustment' : 'Complete reconciliation'}</Button>
          {!zero && !adjusting && <Button onClick={() => setAdjusting(true)}>Record an adjustment…</Button>}
          <Button variant="ghost" onClick={() => cancel.mutate()}>Cancel (changes nothing in your ledger)</Button>
        </div>
      </Card>
      <Card className="overflow-x-auto">
        <div className="flex gap-2 border-b border-border p-2 text-sm"><Button size="sm" onClick={() => sel.mutate({ ids, on: true })}>Select all</Button><Button size="sm" onClick={() => sel.mutate({ ids: v.candidates.filter((c) => c.status === 'cleared').map((c) => c.posting_id), on: true })}>Select cleared</Button><Button size="sm" variant="ghost" onClick={() => sel.mutate({ ids, on: false })}>Clear selection</Button></div>
        <table className="w-full text-sm"><caption className="sr-only">Transactions available for this statement</caption>
          <thead className="bg-panel2 text-xs text-muted"><tr><th className="w-10 px-3 py-2"><span className="sr-only">On statement</span></th><th className="text-left">Date</th><th className="text-left">Payee</th><th className="text-left">Memo</th><th className="px-3 text-right">Amount</th></tr></thead>
          <tbody>{v.candidates.map((c) => (
            <tr key={c.posting_id} className={`border-t border-border ${c.selected ? 'bg-accentsoft/30' : ''}`}>
              <td className="px-3 py-1.5"><input type="checkbox" aria-label={`On statement: ${c.date} ${c.payee ?? c.memo}`} checked={c.selected} onChange={(e) => sel.mutate({ ids: [c.posting_id], on: e.target.checked })} /></td>
              <td className="num">{c.date}</td><td>{c.payee ?? ''}</td><td className="text-muted">{c.memo}</td>
              <td className={`num px-3 text-right ${isNegative(c.amount) ? 'text-danger' : 'text-accent'}`}>{formatMoney(c.amount)}</td></tr>
          ))}</tbody></table>
      </Card>
    </div>
  )
}

function History_({ rows }: { rows: Reconciliation[] }) {
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const [reopen, setReopen] = useState<Reconciliation | null>(null); const [why, setWhy] = useState('')
  const latest = rows.find((r) => r.status === 'completed')
  const m = useMutation({ mutationFn: () => api.reconReopen(reopen!.id, why), onSuccess: () => { toast('info', 'Reopened. The statement’s transactions are cleared (not reconciled) again; the reason was recorded in the audit log.'); setWhy(''); setReopen(null); void qc.invalidateQueries() } })
  if (!rows.length) return null
  return (
    <section aria-label="Reconciliation history">
      <h2 className="mb-2 flex items-center gap-2 text-sm font-medium text-muted"><History size={14} /> History</h2>
      <Card className="divide-y divide-border">
        {rows.map((r) => (
          <div key={r.id} className="flex flex-wrap items-center gap-3 px-4 py-2 text-sm">
            <span className="num w-28">{r.statement_date}</span>
            <Badge tone={r.status === 'completed' ? 'good' : r.status === 'reopened' ? 'warn' : 'info'}>{r.status.replace('_', ' ')}</Badge>
            <span className="num">{formatMoney(r.closing)}</span>
            {r.adjustment_entry_id && <Badge tone="warn">adjustment: {r.note}</Badge>}
            {r.reopen_reason && <span className="text-xs text-muted">reopened: {r.reopen_reason}</span>}
            <div className="flex-1" />
            {latest?.id === r.id && <Button size="sm" onClick={() => setReopen(r)}><RotateCcw size={14} /> Reopen</Button>}
          </div>
        ))}
      </Card>
      <Dialog open={!!reopen} onOpenChange={(o) => !o && setReopen(null)} title="Reopen reconciliation" description="Warning: transactions from this statement become editable again, which can invalidate the reconciliation. This action is recorded in the audit log.">
        <div className="space-y-3"><Field label="Reason (required)"><Input value={why} onChange={(e) => setWhy(e.target.value)} autoFocus /></Field><ErrorNote error={m.error} />
          <div className="flex justify-end gap-2"><Button variant="ghost" onClick={() => setReopen(null)}>Cancel</Button><Button variant="danger" disabled={!why.trim() || m.isPending} onClick={() => m.mutate()}>Reopen</Button></div></div>
      </Dialog>
    </section>
  )
}
