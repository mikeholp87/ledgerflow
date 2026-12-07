import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, PiggyBank, Plus, Target } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, minorToDecimal, parseAmount } from '@/lib/money'
import { isValidIsoDate, today } from '@/lib/dates'
import type { GoalProgress } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

export function Goals() {
  const q = useQuery({ queryKey: ['goals', today()], queryFn: () => api.goals(today()) })
  const [editing, setEditing] = useState<GoalProgress | 'new' | null>(null)
  const [alloc, setAlloc] = useState<GoalProgress | null>(null)
  const [what, setWhat] = useState<GoalProgress | null>(null)
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-1 flex items-center gap-3"><h1 className="text-xl font-semibold">Savings Goals</h1><div className="flex-1" /><Button variant="primary" onClick={() => setEditing('new')}><Plus size={16} /> New goal</Button></div>
      <p className="mb-4 max-w-3xl text-sm text-muted">Goals <strong>earmark</strong> money that already sits in an account. Earmarking does not move money, and the same money can’t count toward two goals. To actually save, make a transfer in Transactions.</p>
      {q.isLoading && <Spinner />}
      <ErrorNote error={q.error} />
      {q.data?.length === 0 && <Card className="p-8 text-center text-muted">No goals yet. Create one for an emergency fund, a trip or a big purchase.</Card>}
      <div className="grid gap-4 lg:grid-cols-2">
        {(q.data ?? []).map((g) => (
          <Card key={g.goal.id} className="p-4">
            <div className="mb-2 flex items-start justify-between gap-2">
              <div><h2 className="flex items-center gap-2 font-medium"><Target size={16} className="text-accent" />{g.goal.name}</h2><div className="text-xs text-muted">Priority {g.goal.priority}{g.goal.deadline ? ` · by ${g.goal.deadline}` : ''}</div></div>
              <div className="flex gap-1"><Button size="icon" variant="ghost" aria-label={`Edit ${g.goal.name}`} onClick={() => setEditing(g)}><Pencil size={14} /></Button></div>
            </div>
            <div className="num mb-1 flex justify-between text-sm"><span>{formatMoney(g.allocated)} of {formatMoney(g.goal.target)}</span><span className="font-medium">{g.percent_funded}%</span></div>
            <div className="mb-3 h-2 overflow-hidden rounded bg-panel2" role="progressbar" aria-label={`${g.goal.name} progress`} aria-valuenow={Math.min(100, Number(g.percent_funded))} aria-valuemin={0} aria-valuemax={100}><div className={`h-full ${g.funded ? 'bg-accent' : 'bg-info'}`} style={{ width: `${Math.min(100, Number(g.percent_funded))}%` }} /></div>
            <div className="mb-2 flex flex-wrap gap-1.5">
              {g.funded && <Badge tone="good">✓ Fully funded</Badge>}{g.overdue && <Badge tone="bad">▲ Past deadline</Badge>}
              {g.on_track === true && !g.funded && <Badge tone="good">✓ On track</Badge>}{g.on_track === false && <Badge tone="warn">! Behind plan</Badge>}
              {g.over_allocated_accounts.length > 0 && <Badge tone="bad">Earmarked money was spent from {g.over_allocated_accounts.join(', ')}</Badge>}
              {g.missing_rates.length > 0 && <Badge tone="warn">No rate {g.missing_rates.join(', ')}</Badge>}
            </div>
            <dl className="grid grid-cols-2 gap-x-4 gap-y-1 text-sm">
              <dt className="text-muted">Remaining</dt><dd className="num text-right">{formatMoney(g.remaining)}</dd>
              {g.required_monthly && <><dt className="text-muted">Needed per month ({g.months_left} mo left)</dt><dd className="num text-right">{formatMoney(g.required_monthly)}</dd></>}
              {BigInt(g.goal.monthly_contribution.minor) > 0n && <><dt className="text-muted">Planned per month</dt><dd className="num text-right">{formatMoney(g.goal.monthly_contribution)}</dd></>}
              {g.shortfall_monthly && <><dt className="text-warn">Shortfall per month</dt><dd className="num text-right text-warn">{formatMoney(g.shortfall_monthly)}</dd></>}
              {g.estimated_completion && !g.funded && <><dt className="text-muted">Estimated completion</dt><dd className="num text-right">{g.estimated_completion}</dd></>}
            </dl>
            {g.allocations.length > 0 && <ul className="mt-2 text-xs text-muted">{g.allocations.map((a) => <li key={a.account_id}>{formatMoney(a.amount)} earmarked in {a.account_name}</li>)}</ul>}
            <div className="mt-3 flex flex-wrap gap-2"><Button size="sm" variant="primary" onClick={() => setAlloc(g)}><PiggyBank size={14} /> Earmark money</Button><Button size="sm" onClick={() => setWhat(g)}>What if…</Button></div>
          </Card>
        ))}
      </div>
      <GoalDialog target={editing} onClose={() => setEditing(null)} />
      <Allocate g={alloc} onClose={() => setAlloc(null)} />
      <WhatIf g={what} onClose={() => setWhat(null)} />
    </div>
  )
}

function GoalDialog({ target, onClose }: { target: GoalProgress | 'new' | null; onClose: () => void }) {
  const ws = useSession((s) => s.workspace)
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const existing = target && target !== 'new' ? target.goal : null
  const cur = existing?.target.currency ?? ws?.reporting_currency ?? 'USD'
  const [key, setKey] = useState<unknown>(null)
  const [name, setName] = useState(''); const [tgt, setTgt] = useState(''); const [dl, setDl] = useState(''); const [pr, setPr] = useState('3'); const [mc, setMc] = useState(''); const [notes, setNotes] = useState(''); const [st, setSt] = useState('active')
  if (key !== target) {
    setKey(target)
    if (target) { setName(existing?.name ?? ''); setTgt(existing ? minorToDecimal(existing.target.minor, exponentOf(cur)) : ''); setDl(existing?.deadline ?? ''); setPr(String(existing?.priority ?? 3)); setMc(existing && existing.monthly_contribution.minor !== '0' ? minorToDecimal(existing.monthly_contribution.minor, exponentOf(cur)) : ''); setNotes(existing?.notes ?? ''); setSt(existing?.status ?? 'active') }
  }
  const t = parseAmount(tgt, cur), c = mc ? parseAmount(mc, cur) : { currency: cur, minor: '0' }
  const bad = !name.trim() || !t || t.minor.startsWith('-') || t.minor === '0' || !c || c.minor.startsWith('-') || (dl !== '' && !isValidIsoDate(dl))
  const m = useMutation({
    mutationFn: async (): Promise<void> => existing
      ? api.goalUpdate(existing.id, { name, target: t, deadline: dl, priority: Number(pr), monthly_contribution: c, notes, status: st })
      : void (await api.goalCreate({ name, target: t, deadline: dl || null, priority: Number(pr), monthly_contribution: c, notes })),
    onSuccess: () => { toast('success', 'Goal saved.'); void qc.invalidateQueries({ queryKey: ['goals'] }); onClose() },
  })
  return (
    <Dialog open={!!target} onOpenChange={(o) => !o && onClose()} title={existing ? 'Edit goal' : 'New goal'} wide>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Name" className="sm:col-span-2"><Input value={name} onChange={(e) => setName(e.target.value)} autoFocus /></Field>
        <Field label={`Target amount (${cur})`}><Input inputMode="decimal" className="num text-right" value={tgt} onChange={(e) => setTgt(e.target.value)} /></Field>
        <Field label="Deadline (optional)"><Input type="date" value={dl} onChange={(e) => setDl(e.target.value)} /></Field>
        <Field label="Planned contribution per month"><Input inputMode="decimal" className="num text-right" value={mc} onChange={(e) => setMc(e.target.value)} /></Field>
        <Field label="Priority"><Select value={pr} onChange={(e) => setPr(e.target.value)}>{[1, 2, 3, 4, 5].map((n) => <option key={n} value={n}>{n}{n === 1 ? ' (highest)' : n === 5 ? ' (lowest)' : ''}</option>)}</Select></Field>
        {existing && <Field label="Status"><Select value={st} onChange={(e) => setSt(e.target.value)}><option value="active">Active</option><option value="achieved">Achieved</option><option value="archived">Archived</option></Select></Field>}
        <Field label="Notes" className="sm:col-span-2"><Input value={notes} onChange={(e) => setNotes(e.target.value)} /></Field>
      </div>
      <ErrorNote error={m.error} />
      <div className="mt-4 flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={bad || m.isPending} onClick={() => m.mutate()}>Save goal</Button></div>
    </Dialog>
  )
}

function Allocate({ g, onClose }: { g: GoalProgress | null; onClose: () => void }) {
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const accts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false), enabled: !!g })
  const events = useQuery({ queryKey: ['goal-events', g?.goal.id], queryFn: () => api.goalEvents(g!.goal.id), enabled: !!g })
  const [acct, setAcct] = useState(''); const [amt, setAmt] = useState(''); const [note, setNote] = useState('')
  const asset = (accts.data?.accounts ?? []).filter((a) => a.kind === 'asset')
  const a = asset.find((x) => String(x.id) === acct)
  const cur = a?.currency ?? 'USD'
  const existing = g?.allocations.find((x) => String(x.account_id) === acct)
  const parsed = parseAmount(amt, cur)
  const bal = accts.data?.balances.find((b) => String(b.account_id) === acct)
  const m = useMutation({ mutationFn: () => api.goalAllocate(g!.goal.id, Number(acct), parsed!, today(), note), onSuccess: () => { toast('success', 'Earmark saved.'); void qc.invalidateQueries({ queryKey: ['goals'] }); void qc.invalidateQueries({ queryKey: ['goal-events'] }); setAmt(''); setNote('') } })
  return (
    <Dialog open={!!g} onOpenChange={(o) => !o && onClose()} title={g ? `Earmark money for “${g.goal.name}”` : ''} description="Sets how much of an account is reserved for this goal (not a transfer). Use 0 to remove the earmark." wide>
      {g && <div className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Account"><Select value={acct} onChange={(e) => { setAcct(e.target.value); const ex = g.allocations.find((x) => String(x.account_id) === e.target.value); setAmt(ex ? minorToDecimal(ex.amount.minor, exponentOf(ex.amount.currency)) : '') }}><option value="">Select…</option>{asset.map((x) => <option key={x.id} value={x.id}>{x.name} ({x.currency})</option>)}</Select></Field>
          <Field label={`Total earmarked for this goal (${cur})`} hint={bal ? `Account balance ${formatMoney(bal.ledger)}${existing ? ` · currently ${formatMoney(existing.amount)}` : ''}` : undefined}><Input inputMode="decimal" className="num text-right" value={amt} onChange={(e) => setAmt(e.target.value)} /></Field>
          <Field label="Note" className="sm:col-span-2"><Input value={note} onChange={(e) => setNote(e.target.value)} placeholder="e.g. January savings" /></Field>
        </div>
        <ErrorNote error={m.error} />
        <div className="flex justify-end"><Button variant="primary" disabled={!acct || !parsed || parsed.minor.startsWith('-') || m.isPending} onClick={() => m.mutate()}>Save earmark</Button></div>
        <h3 className="text-sm font-medium text-muted">Progress history</h3>
        <ul className="max-h-40 overflow-y-auto text-sm">{(events.data ?? []).length === 0 ? <li className="text-muted">No changes yet.</li> : (events.data ?? []).map((e, i) => <li key={i} className="flex justify-between border-t border-border py-1"><span>{e.date} {e.note && <span className="text-muted">· {e.note}</span>}</span><span className={`num ${e.delta.minor.startsWith('-') ? 'text-danger' : 'text-accent'}`}>{formatMoney(e.delta, { sign: true })}</span></li>)}</ul>
      </div>}
    </Dialog>
  )
}

function WhatIf({ g, onClose }: { g: GoalProgress | null; onClose: () => void }) {
  const cur = g?.goal.target.currency ?? 'USD'
  const [monthly, setMonthly] = useState(''); const [rate, setRate] = useState('0'); const [months, setMonths] = useState(36)
  const m = parseAmount(monthly || '0', cur)
  const q = useQuery({
    queryKey: ['proj', g?.goal.id, monthly, rate, months], enabled: !!g && !!m && !m.minor.startsWith('-') && /^\d+(\.\d+)?$/.test(rate),
    queryFn: () => api.goalProject(g!.goal.target, g!.allocated, m!, rate, months),
  })
  const pts = (q.data?.points ?? []).filter((p) => p.month % Math.max(1, Math.floor(months / 12)) === 0 || p.month === q.data?.months_to_target)
  return (
    <Dialog open={!!g} onOpenChange={(o) => !o && onClose()} title={g ? `What if… “${g.goal.name}”` : ''} description="An illustration, not a prediction: contributions plus optional growth, compounded monthly." wide>
      {g && <div className="space-y-3">
        <div className="grid gap-3 sm:grid-cols-3">
          <Field label={`Save per month (${cur})`}><Input inputMode="decimal" className="num text-right" value={monthly} onChange={(e) => setMonthly(e.target.value)} placeholder={minorToDecimal(g.goal.monthly_contribution.minor, exponentOf(cur))} autoFocus /></Field>
          <Field label="Yearly growth (%)"><Input inputMode="decimal" className="num text-right" value={rate} onChange={(e) => setRate(e.target.value)} /></Field>
          <Field label="Look ahead"><Select value={months} onChange={(e) => setMonths(Number(e.target.value))}>{[12, 24, 36, 60, 120].map((n) => <option key={n} value={n}>{n} months</option>)}</Select></Field>
        </div>
        <ErrorNote error={q.error} />
        {q.data && <p role="status" className="rounded-md bg-panel2 px-3 py-2 text-sm">{q.data.months_to_target === null ? `Not reached within ${months} months at this pace.` : q.data.months_to_target === 0 ? 'Already funded.' : `Reaches ${formatMoney(g.goal.target)} in ${q.data.months_to_target} months.`}</p>}
        {q.data && <table className="w-full text-sm"><thead className="text-left text-xs text-muted"><tr><th>Month</th><th className="text-right">Projected balance</th><th className="text-right">% of target</th></tr></thead>
          <tbody>{pts.map((p) => <tr key={p.month} className="border-t border-border"><td className="py-1">{p.month}</td><td className="num text-right">{formatMoney(p.balance)}</td><td className="num text-right">{(Number((BigInt(p.balance.minor) * 1000n) / BigInt(g.goal.target.minor)) / 10).toFixed(1)}%</td></tr>)}</tbody></table>}
      </div>}
    </Dialog>
  )
}
