import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, minorToDecimal, parseAmount } from '@/lib/money'
import { today, isValidIsoDate } from '@/lib/dates'
import type { Account, CategorizedTx, EntryKind, Meta, Money, Status } from '@/lib/types'
import { Button, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

type Kind = 'expense' | 'income' | 'refund' | 'transfer' | 'fx' | 'loan'
const KINDS: [Kind, string][] = [['expense', 'Expense'], ['income', 'Income'], ['transfer', 'Transfer'], ['fx', 'Currency transfer'], ['loan', 'Loan payment'], ['refund', 'Refund']]

interface Line { category: string; amount: string; memo: string }

export function TransactionDialog() {
  const { quickAdd, closeQuickAdd, toast, accountId } = useSession()
  const qc = useQueryClient()
  const accounts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false), enabled: quickAdd.open })
  const categories = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false), enabled: quickAdd.open })
  const payees = useQuery({ queryKey: ['payees'], queryFn: api.payees, enabled: quickAdd.open })
  const sourceId = quickAdd.editId
  const editing = quickAdd.duplicate ? null : sourceId
  const detail = useQuery({ queryKey: ['entry', sourceId], queryFn: () => api.txGet(sourceId as number), enabled: quickAdd.open && sourceId != null })

  const real = useMemo(() => accounts.data?.accounts ?? [], [accounts.data])
  const [kind, setKind] = useState<Kind>('expense')
  const [date, setDate] = useState(today())
  const [account, setAccount] = useState('')
  const [account2, setAccount2] = useState('')
  const [payee, setPayee] = useState('')
  const [memo, setMemo] = useState('')
  const [reference, setReference] = useState('')
  const [tags, setTags] = useState('')
  const [business, setBusiness] = useState(false)
  const [cleared, setCleared] = useState(false)
  const [lines, setLines] = useState<Line[]>([{ category: '', amount: '', memo: '' }])
  const [amount, setAmount] = useState('')
  const [received, setReceived] = useState('')
  const [fee, setFee] = useState('')
  const [principal, setPrincipal] = useState('')
  const [interest, setInterest] = useState('')
  const [fees, setFees] = useState('')
  const [touched, setTouched] = useState(false)

  // reset when opened
  useEffect(() => {
    if (!quickAdd.open) return
    setTouched(false)
    setKind((quickAdd.kind as Kind) ?? 'expense')
    setDate(today()); setPayee(''); setMemo(''); setReference(''); setTags(''); setBusiness(false); setCleared(false)
    setLines([{ category: '', amount: '', memo: '' }]); setAmount(''); setReceived(''); setFee(''); setPrincipal(''); setInterest(''); setFees('')
    setAccount(accountId ? String(accountId) : ''); setAccount2('')
  }, [quickAdd.open, quickAdd.kind, accountId])

  // populate when editing
  useEffect(() => {
    const d = detail.data
    if (!d || sourceId == null) return
    if (quickAdd.duplicate) setDate(today())
    const realIds = new Set(real.map((a) => a.id))
    const realPostings = d.postings.filter((p) => realIds.has(p.account_id))
    setDate(quickAdd.duplicate ? today() : d.date); setPayee(d.payee ?? ''); setMemo(d.memo); setReference(d.reference); setTags(d.tags.join(', '))
    setBusiness(d.classification === 'business')
    setCleared(realPostings[0]?.status === 'cleared')
    if (d.kind === 'transfer') {
      const [from, to] = [realPostings.find((p) => BigInt(p.amount.minor) < 0n), realPostings.find((p) => BigInt(p.amount.minor) > 0n)]
      setKind('transfer'); setAccount(String(from?.account_id ?? '')); setAccount2(String(to?.account_id ?? ''))
      setAmount(to ? minorToDecimal(to.amount.minor, exponentOf(to.amount.currency)) : '')
    } else if (d.kind === 'expense' || d.kind === 'income' || d.kind === 'refund') {
      setKind(d.kind); setAccount(String(realPostings[0]?.account_id ?? ''))
      setLines(d.postings.filter((p) => !realIds.has(p.account_id)).map((p) => ({
        category: String(p.account_id),
        amount: minorToDecimal(p.amount.minor.replace('-', ''), exponentOf(p.amount.currency)), memo: p.memo,
      })))
    }
  }, [detail.data, sourceId, real, quickAdd.duplicate])

  const acct = (id: string): Account | undefined => real.find((a) => String(a.id) === id)
  const a1 = acct(account), a2 = acct(account2)
  const cur1 = a1?.currency ?? 'USD'
  const cur2 = a2?.currency ?? 'USD'
  const cats = (categories.data ?? []).filter((c) => !c.is_system || c.subtype === 'uncategorized' || c.subtype === 'uncategorized_income')
  const catKind = kind === 'income' ? 'income' : 'expense'
  const catList = cats.filter((c) => c.kind === catKind)
  const isCat = kind === 'expense' || kind === 'income' || kind === 'refund'
  const editable = sourceId == null || (detail.data && ['expense', 'income', 'refund', 'transfer'].includes(detail.data.kind))

  const meta: Meta = {
    date, payee: payee.trim() || null, memo, reference, classification: business ? 'business' : 'personal',
    tags: tags.split(',').map((t) => t.trim()).filter(Boolean), status: (cleared ? 'cleared' : 'pending') as Status,
  }

  function problems(): string | null {
    if (!isValidIsoDate(date)) return 'Enter a valid date.'
    if (!a1) return kind === 'loan' ? 'Choose the paying account.' : 'Choose an account.'
    if (isCat) {
      if (!lines.length) return 'Add at least one category line.'
      for (const l of lines) {
        if (!l.category) return 'Choose a category for every line.'
        const m = parseAmount(l.amount, cur1)
        if (!m || BigInt(m.minor) <= 0n) return `Enter a positive amount in ${cur1} for every line.`
      }
    } else if (kind === 'transfer') {
      if (!a2) return 'Choose the destination account.'
      if (account === account2) return 'Choose two different accounts.'
      if (a1.currency !== a2.currency) return 'These accounts use different currencies. Use “Currency transfer”.'
      const m = parseAmount(amount, cur1); if (!m || BigInt(m.minor) <= 0n) return 'Enter a positive amount.'
    } else if (kind === 'fx') {
      if (!a2) return 'Choose the destination account.'
      if (a1.currency === a2.currency) return 'Currency transfers need accounts in different currencies.'
      const s = parseAmount(amount, cur1), r = parseAmount(received, cur2)
      if (!s || BigInt(s.minor) <= 0n) return `Enter the amount sent in ${cur1}.`
      if (!r || BigInt(r.minor) <= 0n) return `Enter the amount actually received in ${cur2}.`
      if (fee && !parseAmount(fee, cur1)) return 'Enter a valid fee (in the source currency).'
    } else if (kind === 'loan') {
      if (!a2) return 'Choose the loan account.'
      const p = parseAmount(principal || '0', cur1), i = parseAmount(interest || '0', cur1), f = parseAmount(fees || '0', cur1)
      if (!p || !i || !f) return 'Enter valid amounts.'
      if (BigInt(p.minor) + BigInt(i.minor) + BigInt(f.minor) <= 0n) return 'The payment must be greater than zero.'
    }
    return null
  }
  const problem = problems()

  const total = useMemo(() => {
    let t = 0n
    for (const l of lines) { const m = parseAmount(l.amount, cur1); if (m) t += BigInt(m.minor) }
    return minorToDecimal(t.toString(), exponentOf(cur1))
  }, [lines, cur1])

  const save = useMutation({
    mutationFn: async () => {
      const m = (s: string, c: string): Money => parseAmount(s || '0', c) as Money
      if (isCat) {
        const req: CategorizedTx = { meta, account_id: Number(account), splits: lines.map((l) => ({ category_id: Number(l.category), amount: m(l.amount, cur1), memo: l.memo })) }
        if (editing != null) return api.txUpdateCategorized(editing, kind as EntryKind, req, 'edited')
        return kind === 'expense' ? api.txExpense(req) : kind === 'income' ? api.txIncome(req) : api.txRefund(req)
      }
      if (kind === 'transfer') {
        const req = { meta, from_account: Number(account), to_account: Number(account2), amount: m(amount, cur1) }
        return editing != null ? api.txUpdateTransfer(editing, req, 'edited') : api.txTransfer(req)
      }
      if (kind === 'fx') {
        return api.txFxTransfer({ meta, from_account: Number(account), to_account: Number(account2), sent: m(amount, cur1), received: m(received, cur2), fee: fee ? m(fee, cur1) : null })
      }
      return api.txLoanPayment({ meta, from_account: Number(account), loan_account: Number(account2), principal: m(principal, cur1), interest: m(interest, cur1), fees: m(fees, cur1) })
    },
    onSuccess: () => {
      void qc.invalidateQueries()
      toast('success', editing != null ? 'Transaction updated (previous version kept in history).' : 'Transaction saved.')
      closeQuickAdd()
    },
  })

  const assetLike = real.filter((a) => a.kind === 'asset' || a.kind === 'liability')
  const loans = real.filter((a) => a.kind === 'liability')

  return (
    <Dialog open={quickAdd.open} onOpenChange={(o) => !o && closeQuickAdd()} title={editing != null ? 'Edit transaction' : quickAdd.duplicate ? 'Duplicate transaction' : 'New transaction'} wide
      description={editing != null ? 'The previous version is preserved in the transaction history.' : undefined}>
      {!editable ? (
        <p className="text-sm text-muted">This kind of transaction can’t be edited here. Void it and enter a new one to keep a clean audit trail.</p>
      ) : (
        <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); setTouched(true); if (!problem) save.mutate() }}>
          {sourceId == null && (
            <div role="tablist" aria-label="Transaction type" className="flex flex-wrap gap-1">
              {KINDS.map(([k, label]) => (
                <button key={k} type="button" role="tab" aria-selected={kind === k} onClick={() => setKind(k)}
                  className={`rounded-md px-3 py-1.5 text-sm ${kind === k ? 'bg-accent text-accentfg' : 'bg-panel2 text-muted hover:text-fg'}`}>{label}</button>
              ))}
            </div>
          )}
          <div className="grid gap-3 sm:grid-cols-3">
            <Field label="Date"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
            <Field label={kind === 'transfer' || kind === 'fx' ? 'From account' : kind === 'loan' ? 'Pay from' : 'Account'} className="sm:col-span-2">
              <Select value={account} onChange={(e) => setAccount(e.target.value)}>
                <option value="">Select…</option>
                {assetLike.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}
              </Select>
            </Field>
          </div>
          {(kind === 'transfer' || kind === 'fx' || kind === 'loan') && (
            <Field label={kind === 'loan' ? 'Loan account' : 'To account'}>
              <Select value={account2} onChange={(e) => setAccount2(e.target.value)}>
                <option value="">Select…</option>
                {(kind === 'loan' ? loans : assetLike).filter((a) => String(a.id) !== account).map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}
              </Select>
            </Field>
          )}
          {isCat && (
            <fieldset className="space-y-2">
              <legend className="mb-1 text-xs font-medium text-muted">Categories {lines.length > 1 ? '(split)' : ''}</legend>
              {lines.map((l, i) => (
                <div key={i} className="grid grid-cols-[1fr_8rem_auto] items-end gap-2">
                  <Select aria-label={`Category ${i + 1}`} value={l.category} onChange={(e) => setLines(lines.map((x, j) => j === i ? { ...x, category: e.target.value } : x))}>
                    <option value="">Category…</option>
                    {catList.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
                  </Select>
                  <Input aria-label={`Amount ${i + 1} (${cur1})`} inputMode="decimal" placeholder="0.00" className="num text-right" value={l.amount}
                    onChange={(e) => setLines(lines.map((x, j) => j === i ? { ...x, amount: e.target.value } : x))} />
                  <Button variant="ghost" size="icon" aria-label="Remove line" disabled={lines.length === 1} onClick={() => setLines(lines.filter((_, j) => j !== i))}><Trash2 size={14} /></Button>
                </div>
              ))}
              <div className="flex items-center justify-between">
                <Button size="sm" variant="ghost" onClick={() => setLines([...lines, { category: '', amount: '', memo: '' }])}><Plus size={14} /> Add split line</Button>
                <span className="num text-sm text-muted">Total: {total} {cur1}</span>
              </div>
            </fieldset>
          )}
          {(kind === 'transfer' || kind === 'fx') && (
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label={`Amount sent (${cur1})`}><Input inputMode="decimal" className="num text-right" value={amount} onChange={(e) => setAmount(e.target.value)} /></Field>
              {kind === 'fx' && <>
                <Field label={`Amount received (${cur2})`} hint="Enter what actually arrived."><Input inputMode="decimal" className="num text-right" value={received} onChange={(e) => setReceived(e.target.value)} /></Field>
                <Field label={`Fee (${cur1}, optional)`}><Input inputMode="decimal" className="num text-right" value={fee} onChange={(e) => setFee(e.target.value)} /></Field>
              </>}
            </div>
          )}
          {kind === 'loan' && (
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label={`Principal (${cur1})`}><Input inputMode="decimal" className="num text-right" value={principal} onChange={(e) => setPrincipal(e.target.value)} /></Field>
              <Field label="Interest"><Input inputMode="decimal" className="num text-right" value={interest} onChange={(e) => setInterest(e.target.value)} /></Field>
              <Field label="Fees"><Input inputMode="decimal" className="num text-right" value={fees} onChange={(e) => setFees(e.target.value)} /></Field>
              <p className="text-xs text-muted sm:col-span-3">Cash leaves by the total; the loan falls by principal only; interest and fees are expenses.</p>
            </div>
          )}
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Payee"><Input list="payee-list" value={payee} onChange={(e) => setPayee(e.target.value)} /></Field>
            <Field label="Memo"><Input value={memo} onChange={(e) => setMemo(e.target.value)} /></Field>
            <Field label="Reference"><Input value={reference} onChange={(e) => setReference(e.target.value)} /></Field>
            <Field label="Tags (comma separated)"><Input value={tags} onChange={(e) => setTags(e.target.value)} /></Field>
          </div>
          <datalist id="payee-list">{(payees.data ?? []).map((p) => <option key={p.id} value={p.name} />)}</datalist>
          <div className="flex gap-4 text-sm">
            <label className="flex items-center gap-2"><input type="checkbox" checked={business} onChange={(e) => setBusiness(e.target.checked)} /> Business</label>
            <label className="flex items-center gap-2"><input type="checkbox" checked={cleared} onChange={(e) => setCleared(e.target.checked)} /> Already cleared at bank</label>
          </div>
          {touched && problem && <p role="alert" className="text-sm text-danger">{problem}</p>}
          <ErrorNote error={save.error} />
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={closeQuickAdd}>Cancel</Button>
            <Button variant="primary" type="submit" disabled={save.isPending}>{save.isPending ? <Spinner /> : null} {editing != null ? 'Save changes' : 'Save transaction'}</Button>
          </div>
        </form>
      )}
    </Dialog>
  )
}
