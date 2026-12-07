import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { parseAmount } from '@/lib/money'
import type { Account, Rule, RuleActions, RuleApplied, RuleCondition, RuleField, RuleInput, RuleOp } from '@/lib/types'
import { Badge, Button, Card, ConfirmDialog, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

const FIELD_LABEL: Record<RuleField, string> = { payee: 'Payee', memo: 'Memo', amount: 'Amount (absolute)', direction: 'Direction', account: 'Account' }
const OPS: Record<RuleField, [RuleOp, string][]> = {
  payee: [['contains', 'contains'], ['equals', 'is exactly'], ['starts_with', 'starts with'], ['ends_with', 'ends with'], ['regex', 'matches pattern']],
  memo: [['contains', 'contains'], ['equals', 'is exactly'], ['starts_with', 'starts with'], ['ends_with', 'ends with'], ['regex', 'matches pattern']],
  amount: [['equals', 'equals'], ['gt', 'is more than'], ['gte', 'is at least'], ['lt', 'is less than'], ['lte', 'is at most']],
  direction: [['is', 'is']],
  account: [['is', 'is']],
}
const blankCondition = (): RuleCondition => ({ field: 'payee', op: 'contains', value: '' })
const blankActions = (): RuleActions => ({ set_category: null, set_payee: null, add_tags: [], set_classification: null, transfer_account: null })
const blank = (): RuleInput => ({ name: '', priority: 100, enabled: true, conditions: [blankCondition()], actions: blankActions() })

export function Rules() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const rules = useQuery({ queryKey: ['rules'], queryFn: api.rules })
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const accounts = (overview.data?.accounts ?? []).filter((a) => (a.kind === 'asset' || a.kind === 'liability') && !a.is_archived)
  const [editing, setEditing] = useState<{ id: number | null; input: RuleInput } | null>(null)
  const [deleting, setDeleting] = useState<Rule | null>(null)
  const refresh = () => void qc.invalidateQueries({ queryKey: ['rules'] })
  const del = useMutation({ mutationFn: (id: number) => api.ruleDelete(id), onSuccess: refresh, onError: (e: Error) => toast('error', e.message) })
  const toggle = useMutation({ mutationFn: (r: Rule) => api.ruleUpdate(r.id, { ...r, enabled: !r.enabled }), onSuccess: refresh, onError: (e: Error) => toast('error', e.message) })

  const nameOf = (id: number | null) => [...(cats.data ?? []), ...accounts].find((a) => a.id === id)?.name ?? '?'
  const describe = (r: Rule) => {
    const when = r.conditions.map((c) => `${FIELD_LABEL[c.field].toLowerCase()} ${OPS[c.field].find((o) => o[0] === c.op)?.[1] ?? c.op} “${c.field === 'account' ? nameOf(Number(c.value)) : c.value}”`).join(' and ')
    const a = r.actions
    const then = [a.set_category && `category ${nameOf(a.set_category)}`, a.transfer_account && `transfer ${nameOf(a.transfer_account)}`, a.set_payee && `payee “${a.set_payee}”`, a.add_tags.length > 0 && `tags ${a.add_tags.join(', ')}`, a.set_classification && a.set_classification].filter(Boolean).join(', ')
    return { when, then }
  }

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-1 flex items-center gap-3"><h1 className="text-xl font-semibold">Rules</h1>
        <Button variant="primary" onClick={() => setEditing({ id: null, input: blank() })}><Plus size={16} /> New rule</Button></div>
      <p className="mb-4 max-w-3xl text-sm text-muted">Rules fill in categories, payee names, tags and transfers on lines you import. They run when a statement is prepared for review, never on transactions already in your ledger, and you can change anything before confirming. The first matching rule wins each field; lower numbers run first.</p>
      {rules.isLoading ? <Spinner /> : (rules.data ?? []).length === 0 ? <Card className="p-6 text-sm text-muted">No rules yet. Create one, for example “payee contains STARBUCKS → category Food and groceries”.</Card> : (
        <Card className="overflow-x-auto">
          <table aria-label="Rules" className="w-full min-w-[44rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-2">Order</th><th>Rule</th><th>When → then</th><th>Status</th><th><span className="sr-only">Actions</span></th></tr></thead>
            <tbody>{(rules.data ?? []).map((r) => { const d = describe(r); return (
              <tr key={r.id} className="border-b border-border align-top">
                <td className="num p-2">{r.priority}</td><td className="py-2 font-medium">{r.name}</td>
                <td className="py-2 text-muted">When {d.when} → {d.then}</td>
                <td className="py-2"><button type="button" aria-label={`${r.enabled ? 'Disable' : 'Enable'} rule ${r.name}`} onClick={() => toggle.mutate(r)}><Badge tone={r.enabled ? 'good' : 'neutral'}>{r.enabled ? 'On' : 'Off'}</Badge></button></td>
                <td className="p-2 text-right whitespace-nowrap">
                  <Button size="icon" variant="ghost" aria-label={`Edit rule ${r.name}`} onClick={() => setEditing({ id: r.id, input: { name: r.name, priority: r.priority, enabled: r.enabled, conditions: r.conditions, actions: r.actions } })}><Pencil size={14} /></Button>
                  <Button size="icon" variant="ghost" aria-label={`Delete rule ${r.name}`} onClick={() => setDeleting(r)}><Trash2 size={14} /></Button>
                </td></tr>) })}</tbody>
          </table>
        </Card>
      )}
      <ConfirmDialog open={deleting !== null} danger busy={del.isPending} title={`Delete rule “${deleting?.name ?? ''}”?`} description="Transactions it already categorised keep their categories." confirmLabel="Delete rule" onCancel={() => setDeleting(null)} onConfirm={() => { if (deleting) del.mutate(deleting.id, { onSuccess: () => setDeleting(null) }) }} />
      <TestPanel accounts={accounts} />
      {editing && <RuleDialog key={editing.id ?? 'new'} initial={editing} cats={cats.data ?? []} accounts={accounts} onClose={() => setEditing(null)} onSaved={() => { setEditing(null); refresh() }} />}
    </div>
  )
}

function TestPanel({ accounts }: { accounts: Account[] }) {
  const [payee, setPayee] = useState('')
  const [memo, setMemo] = useState('')
  const [amount, setAmount] = useState('-12.50')
  const [accountId, setAccountId] = useState<number | null>(null)
  const acct = accounts.find((a) => a.id === (accountId ?? accounts[0]?.id))
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const test = useMutation({
    mutationFn: async (): Promise<RuleApplied> => {
      const m = parseAmount(amount, acct?.currency ?? 'USD')
      if (!m) throw new Error('Enter an amount like -12.50 (negative = money out)')
      return api.ruleTest(payee, memo, m, acct?.id ?? 0)
    },
  })
  const name = (id: number | null) => [...(cats.data ?? []), ...accounts].find((a) => a.id === id)?.name ?? '?'
  const r = test.data
  return (
    <Card className="mt-6 max-w-3xl p-4">
      <h2 className="mb-2 font-medium">Try your rules</h2>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Payee"><Input value={payee} onChange={(e) => setPayee(e.target.value)} /></Field>
        <Field label="Memo"><Input value={memo} onChange={(e) => setMemo(e.target.value)} /></Field>
        <Field label="Amount (negative = money out)"><Input value={amount} onChange={(e) => setAmount(e.target.value)} /></Field>
        <Field label="Account"><Select value={acct?.id ?? ''} onChange={(e) => setAccountId(Number(e.target.value))}>{accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
      </div>
      <Button className="mt-3" onClick={() => test.mutate()} disabled={test.isPending}>Test</Button>
      <ErrorNote error={test.error} />
      {r && <p className="mt-3 text-sm" role="status">
        {r.rule_ids.length === 0 ? 'No rule matches this line.' : <>Would set: {[r.category && `category ${name(r.category)}`, r.transfer_account && `transfer ${name(r.transfer_account)}`, r.payee && `payee “${r.payee}”`, r.tags.length > 0 && `tags ${r.tags.join(', ')}`, r.classification].filter(Boolean).join(' · ')}</>}
      </p>}
    </Card>
  )
}

function RuleDialog({ initial, cats, accounts, onClose, onSaved }: { initial: { id: number | null; input: RuleInput }; cats: Account[]; accounts: Account[]; onClose: () => void; onSaved: () => void }) {
  const [r, setR] = useState<RuleInput>(initial.input)
  const [tags, setTags] = useState(initial.input.actions.add_tags.join(', '))
  const save = useMutation({
    mutationFn: async (): Promise<void> => {
      const input: RuleInput = { ...r, name: r.name.trim(), actions: { ...r.actions, set_payee: r.actions.set_payee?.trim() || null, add_tags: tags.split(',').map((t) => t.trim()).filter(Boolean) } }
      if (initial.id === null) await api.ruleCreate(input)
      else await api.ruleUpdate(initial.id, input)
    },
    onSuccess: onSaved,
  })
  const setCond = (i: number, p: Partial<RuleCondition>) => setR({ ...r, conditions: r.conditions.map((c, j) => (j === i ? { ...c, ...p } : c)) })
  const setAct = (p: Partial<RuleActions>) => setR({ ...r, actions: { ...r.actions, ...p } })
  const expense = cats.filter((c) => c.kind === 'expense' && !c.is_archived)
  const income = cats.filter((c) => c.kind === 'income' && !c.is_archived)
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={initial.id === null ? 'New rule' : 'Edit rule'} description="All conditions must match. Patterns use a safe, linear-time engine and are case-insensitive.">
      <div className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-3">
          <Field label="Name" className="sm:col-span-2"><Input value={r.name} onChange={(e) => setR({ ...r, name: e.target.value })} /></Field>
          <Field label="Order (lower runs first)"><Input type="number" value={r.priority} onChange={(e) => setR({ ...r, priority: Number(e.target.value) })} /></Field>
        </div>
        <fieldset className="space-y-2"><legend className="text-xs font-medium text-muted">When all of these are true</legend>
          {r.conditions.map((c, i) => (
            <div key={i} className="flex flex-wrap items-end gap-2">
              <Field label={`Field ${i + 1}`}><Select value={c.field} onChange={(e) => { const f = e.target.value as RuleField; setCond(i, { field: f, op: OPS[f][0]?.[0] ?? 'contains', value: f === 'direction' ? 'out' : f === 'account' ? String(accounts[0]?.id ?? '') : '' }) }}>
                {(Object.keys(FIELD_LABEL) as RuleField[]).map((f) => <option key={f} value={f}>{FIELD_LABEL[f]}</option>)}</Select></Field>
              <Field label={`Comparison ${i + 1}`}><Select value={c.op} onChange={(e) => setCond(i, { op: e.target.value as RuleOp })}>{OPS[c.field].map(([o, l]) => <option key={o} value={o}>{l}</option>)}</Select></Field>
              {c.field === 'direction' ? <Field label={`Value ${i + 1}`}><Select value={c.value} onChange={(e) => setCond(i, { value: e.target.value })}><option value="out">money out</option><option value="in">money in</option></Select></Field>
                : c.field === 'account' ? <Field label={`Value ${i + 1}`}><Select value={c.value} onChange={(e) => setCond(i, { value: e.target.value })}>{accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
                  : <Field label={`Value ${i + 1}`} className="min-w-40 flex-1"><Input value={c.value} onChange={(e) => setCond(i, { value: e.target.value })} placeholder={c.field === 'amount' ? '25.00' : ''} /></Field>}
              {r.conditions.length > 1 && <Button variant="ghost" size="icon" aria-label={`Remove condition ${i + 1}`} onClick={() => setR({ ...r, conditions: r.conditions.filter((_, j) => j !== i) })}><Trash2 size={14} /></Button>}
            </div>
          ))}
          {r.conditions.length < 10 && <Button size="sm" onClick={() => setR({ ...r, conditions: [...r.conditions, blankCondition()] })}><Plus size={14} /> Add condition</Button>}
        </fieldset>
        <fieldset className="grid gap-3 sm:grid-cols-2"><legend className="mb-1 text-xs font-medium text-muted">Then</legend>
          <Field label="Set category"><Select value={r.actions.set_category ?? ''} onChange={(e) => setAct({ set_category: e.target.value ? Number(e.target.value) : null, transfer_account: null })}>
            <option value="">(don’t change)</option><optgroup label="Expense">{expense.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</optgroup><optgroup label="Income">{income.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</optgroup></Select></Field>
          <Field label="Or mark as transfer to"><Select value={r.actions.transfer_account ?? ''} onChange={(e) => setAct({ transfer_account: e.target.value ? Number(e.target.value) : null, set_category: null })}>
            <option value="">(not a transfer)</option>{accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
          <Field label="Rename payee to"><Input value={r.actions.set_payee ?? ''} onChange={(e) => setAct({ set_payee: e.target.value })} /></Field>
          <Field label="Add tags" hint="Comma separated"><Input value={tags} onChange={(e) => setTags(e.target.value)} /></Field>
          <Field label="Classification"><Select value={r.actions.set_classification ?? ''} onChange={(e) => setAct({ set_classification: (e.target.value || null) as RuleActions['set_classification'] })}>
            <option value="">(don’t change)</option><option value="personal">Personal</option><option value="business">Business</option></Select></Field>
        </fieldset>
        <label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={r.enabled} onChange={(e) => setR({ ...r, enabled: e.target.checked })} /> Rule is on</label>
        <ErrorNote error={save.error} />
        <div className="flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={save.isPending} onClick={() => save.mutate()}>Save rule</Button></div>
      </div>
    </Dialog>
  )
}
