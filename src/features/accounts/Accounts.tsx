import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Archive, ArchiveRestore, Plus } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney } from '@/lib/money'
import { parseAmount } from '@/lib/money'
import { today, isValidIsoDate } from '@/lib/dates'
import type { Account, AccountBalance } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

const ASSET = [['checking', 'Checking'], ['savings', 'Savings'], ['cash', 'Cash wallet'], ['e_wallet', 'E-wallet'], ['wise', 'Multi-currency balance (e.g. Wise)'], ['paypal', 'PayPal balance'], ['investment', 'Investment'], ['brokerage', 'Brokerage'], ['retirement', 'Retirement'], ['crypto', 'Cryptocurrency'], ['property', 'Property / other asset'], ['business', 'Business account']]
const LIAB = [['credit_card', 'Credit card'], ['mortgage', 'Mortgage'], ['personal_loan', 'Personal loan'], ['vehicle_loan', 'Vehicle loan'], ['other_liability', 'Other liability']]
const label = (s: string) => [...ASSET, ...LIAB].find(([v]) => v === s)?.[1] ?? s

export function Accounts() {
  const [showArchived, setShowArchived] = useState(false)
  const [adding, setAdding] = useState(false)
  const { go, toast } = useSession()
  const qc = useQueryClient()
  const q = useQuery({ queryKey: ['accounts', showArchived], queryFn: () => api.accountsOverview(showArchived) })
  const archive = useMutation({
    mutationFn: (a: Account) => api.accountSetArchived(a.id, !a.is_archived),
    onSuccess: () => void qc.invalidateQueries(),
    onError: (e: Error) => toast('error', e.message),
  })
  const bal = (id: number) => q.data?.balances.find((b) => b.account_id === id)
  const groups: [string, Account[]][] = [
    ['Assets', (q.data?.accounts ?? []).filter((a) => a.kind === 'asset')],
    ['Liabilities', (q.data?.accounts ?? []).filter((a) => a.kind === 'liability')],
  ]
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-4 flex items-center gap-3">
        <h1 className="text-xl font-semibold">Accounts</h1>
        <div className="flex-1" />
        <label className="flex items-center gap-2 text-sm text-muted"><input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} /> Show archived</label>
        <Button variant="primary" onClick={() => setAdding(true)}><Plus size={16} /> Add account</Button>
      </div>
      {q.isLoading && <Spinner />}
      {q.data && q.data.accounts.length === 0 && <Card className="p-8 text-center text-muted">No accounts yet. Add your first account to start tracking money.</Card>}
      {groups.map(([title, list]) => list.length > 0 && (
        <section key={title} className="mb-6">
          <h2 className="mb-2 text-sm font-medium text-muted">{title}</h2>
          <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {list.map((a) => (
              <Card key={a.id} className={`p-4 ${a.is_archived ? 'opacity-60' : ''}`}>
                <div className="flex items-start justify-between gap-2">
                  <button type="button" className="text-left" onClick={() => go('transactions', { accountId: a.id })}>
                    <div className="font-medium hover:underline">{a.name}</div>
                    <div className="text-xs text-muted">{label(a.subtype)}{a.institution ? ` · ${a.institution}` : ''}</div>
                  </button>
                  <div className="flex items-center gap-1"><Badge tone="info">{a.currency}</Badge>
                    <Button variant="ghost" size="icon" aria-label={a.is_archived ? 'Unarchive account' : 'Archive account'} onClick={() => archive.mutate(a)}>{a.is_archived ? <ArchiveRestore size={14} /> : <Archive size={14} />}</Button></div>
                </div>
                <Balance b={bal(a.id)} />
                <button type="button" className="mt-2 text-xs text-info underline" onClick={() => go('reconcile', { accountId: a.id })}>Reconcile with a statement</button>
              </Card>
            ))}
          </div>
        </section>
      ))}
      <AddAccount open={adding} onClose={() => setAdding(false)} />
    </div>
  )
}

function Balance({ b }: { b?: AccountBalance }) {
  if (!b) return null
  const liab = b.kind === 'liability' && b.owed
  return (
    <div className="mt-3">
      <div className="num text-2xl font-semibold">{formatMoney(liab ? (b.owed as NonNullable<typeof b.owed>) : b.ledger)}</div>
      <div className="text-xs text-muted">{liab ? 'amount owed' : 'ledger balance'} · cleared {formatMoney(liab ? { ...b.cleared, minor: b.cleared.minor.replace('-', '') } : b.cleared)}</div>
    </div>
  )
}

function AddAccount({ open, onClose }: { open: boolean; onClose: () => void }) {
  const qc = useQueryClient()
  const toast = useSession((s) => s.toast)
  const currencies = useQuery({ queryKey: ['currencies'], queryFn: api.currencies })
  const ws = useSession((s) => s.workspace)
  const [kind, setKind] = useState<'asset' | 'liability'>('asset')
  const [name, setName] = useState('')
  const [subtype, setSubtype] = useState('checking')
  const [currency, setCurrency] = useState(ws?.reporting_currency ?? 'USD')
  const [institution, setInstitution] = useState('')
  const [masked, setMasked] = useState('')
  const [opening, setOpening] = useState('0.00')
  const [date, setDate] = useState(today())
  const [limit, setLimit] = useState('')
  const [rate, setRate] = useState('')
  const [touched, setTouched] = useState(false)
  const ob = parseAmount(opening, currency)
  const lim = limit ? parseAmount(limit, currency) : null
  const err = !name.trim() ? 'Enter a name.' : !ob ? 'Enter a valid opening balance.' : kind === 'liability' && ob.minor.startsWith('-') ? 'Enter the amount owed as a positive number.' : !isValidIsoDate(date) ? 'Enter a valid date.' : limit && !lim ? 'Enter a valid credit limit.' : null
  const m = useMutation({
    mutationFn: () => api.accountCreate({ name, kind, subtype, currency, institution, masked_number: masked, credit_limit: lim, interest_rate: rate || null, opening_balance: ob, opening_date: date }),
    onSuccess: () => { void qc.invalidateQueries(); toast('success', 'Account created.'); setName(''); setTouched(false); onClose() },
  })
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Add account" description="The opening balance becomes a ledger entry; balances are always derived from the ledger.">
      <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); setTouched(true); if (!err) m.mutate() }}>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Kind"><Select value={kind} onChange={(e) => { const k = e.target.value as 'asset' | 'liability'; setKind(k); setSubtype(k === 'asset' ? 'checking' : 'credit_card') }}><option value="asset">Asset (money you have)</option><option value="liability">Liability (money you owe)</option></Select></Field>
          <Field label="Type"><Select value={subtype} onChange={(e) => setSubtype(e.target.value)}>{(kind === 'asset' ? ASSET : LIAB).map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select></Field>
        </div>
        <Field label="Name"><Input value={name} onChange={(e) => setName(e.target.value)} autoFocus /></Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Currency"><Select value={currency} onChange={(e) => setCurrency(e.target.value)}>{(currencies.data ?? [{ code: currency, exponent: 2 }]).map((c) => <option key={c.code}>{c.code}</option>)}</Select></Field>
          <Field label="Institution"><Input value={institution} onChange={(e) => setInstitution(e.target.value)} /></Field>
          <Field label={kind === 'asset' ? 'Opening balance' : 'Amount currently owed'}><Input inputMode="decimal" className="num text-right" value={opening} onChange={(e) => setOpening(e.target.value)} /></Field>
          <Field label="As of"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
          <Field label="Masked number" hint="Last 4 digits only"><Input value={masked} onChange={(e) => setMasked(e.target.value)} placeholder="•••• 1234" /></Field>
          <Field label="Interest rate % (optional)"><Input inputMode="decimal" value={rate} onChange={(e) => setRate(e.target.value)} /></Field>
          {kind === 'liability' && <Field label="Credit limit (optional)"><Input inputMode="decimal" className="num text-right" value={limit} onChange={(e) => setLimit(e.target.value)} /></Field>}
        </div>
        {touched && err && <p role="alert" className="text-sm text-danger">{err}</p>}
        <ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" type="submit" disabled={m.isPending}>Create account</Button></div>
      </form>
    </Dialog>
  )
}
