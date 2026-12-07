import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlarmClock, Ban, CalendarDays, CheckCircle2, Pause, Play, Plus, TrendingUp } from 'lucide-react'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, minorToDecimal, parseAmount } from '@/lib/money'
import { addDays, currentYm, isValidIsoDate, today, ymAdd, ymLabel } from '@/lib/dates'
import type { NewSchedule, Occurrence, RecurringCandidate, Schedule } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

type Tab = 'upcoming' | 'calendar' | 'schedules' | 'subscriptions' | 'detected'
const TABS: [Tab, string][] = [['upcoming', 'Upcoming'], ['calendar', 'Calendar'], ['schedules', 'Schedules'], ['subscriptions', 'Subscriptions'], ['detected', 'Detected']]
const FREQ: [string, string][] = [['daily', 'Daily'], ['weekly', 'Weekly'], ['biweekly', 'Every two weeks'], ['monthly', 'Monthly'], ['quarterly', 'Quarterly'], ['annual', 'Annually'], ['custom', 'Custom interval']]
const freqLabel = (f: string) => FREQ.find(([k]) => k === f)?.[1] ?? f

export function Bills() {
  const [tab, setTab] = useState<Tab>('upcoming')
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Bills and Income</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">Scheduled items are reminders and drafts. A bill is only “paid” when you record the payment here — LedgerFlow never moves money or contacts your bank.</p>
      <div role="tablist" aria-label="Bills sections" className="mb-4 flex flex-wrap gap-1 border-b border-border">
        {TABS.map(([k, l]) => <button key={k} role="tab" aria-selected={tab === k} onClick={() => setTab(k)} className={`-mb-px border-b-2 px-3 py-2 text-sm ${tab === k ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-fg'}`}>{l}</button>)}
      </div>
      {tab === 'upcoming' && <Upcoming />}
      {tab === 'calendar' && <Calendar />}
      {tab === 'schedules' && <Schedules />}
      {tab === 'subscriptions' && <Subscriptions />}
      {tab === 'detected' && <Detected />}
    </div>
  )
}

function useBills(from: string, to: string) {
  return useQuery({ queryKey: ['bills', from, to, today()], queryFn: () => api.bills(from, to, today()) })
}

function Upcoming() {
  const t = today()
  const q = useBills(addDays(t, -60), addDays(t, 60))
  const [confirming, setConfirming] = useState<Occurrence | null>(null)
  const [snoozing, setSnoozing] = useState<Occurrence | null>(null)
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const skip = useMutation({ mutationFn: (id: number) => api.occSkip(id), onSuccess: () => void qc.invalidateQueries({ queryKey: ['bills'] }), onError: (e: Error) => toast('error', e.message) })
  const pending = (q.data ?? []).filter((o) => o.status === 'pending')
  const groups: [string, Occurrence[]][] = [
    ['Overdue', pending.filter((o) => o.overdue)],
    ['Due soon', pending.filter((o) => !o.overdue && o.due_soon)],
    ['Later', pending.filter((o) => !o.overdue && !o.due_soon)],
  ]
  if (q.isLoading) return <Spinner />
  return (
    <div className="space-y-5">
      <ErrorNote error={q.error} />
      {pending.length === 0 && <Card className="p-6 text-center text-muted">Nothing scheduled. Add a schedule for rent, salary, subscriptions or any recurring item.</Card>}
      {groups.map(([title, list]) => list.length > 0 && (
        <section key={title} aria-label={title}>
          <h2 className={`mb-2 flex items-center gap-2 text-sm font-medium ${title === 'Overdue' ? 'text-danger' : 'text-muted'}`}>{title === 'Overdue' && <AlarmClock size={16} />}{title} <Badge tone={title === 'Overdue' ? 'bad' : 'neutral'}>{list.length}</Badge></h2>
          <Card className="divide-y divide-border">
            {list.map((o) => (
              <div key={o.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm">
                <span className="num w-24 shrink-0">{o.due_date}</span>
                <div className="min-w-48 flex-1"><div className="font-medium">{o.name}</div><div className="text-xs text-muted">{o.kind === 'transfer' ? `${o.account_name} → ${o.to_account_name}` : `${o.account_name} · ${o.category_name ?? ''}`}{o.payee ? ` · ${o.payee}` : ''}</div></div>
                {o.variable && <Badge tone="warn">varies</Badge>}{o.auto_post && <Badge tone="info">auto-post</Badge>}{o.snoozed_until && <Badge>snoozed to {o.snoozed_until}</Badge>}
                <span className={`num w-28 text-right font-medium ${o.kind === 'income' ? 'text-accent' : ''}`}>{o.kind === 'income' ? '+' : ''}{formatMoney(o.amount)}{o.variable ? '*' : ''}</span>
                <div className="flex gap-1">
                  <Button size="sm" variant="primary" onClick={() => setConfirming(o)}><CheckCircle2 size={14} /> {o.kind === 'income' ? 'Received' : 'Paid'}</Button>
                  <Button size="sm" onClick={() => setSnoozing(o)}>Snooze</Button>
                  <Button size="sm" variant="ghost" onClick={() => skip.mutate(o.id)}>Skip</Button>
                </div>
              </div>
            ))}
          </Card>
        </section>
      ))}
      <Confirm occ={confirming} onClose={() => setConfirming(null)} />
      <Snooze occ={snoozing} onClose={() => setSnoozing(null)} />
    </div>
  )
}

function Confirm({ occ, onClose }: { occ: Occurrence | null; onClose: () => void }) {
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const [date, setDate] = useState(today()); const [amt, setAmt] = useState('')
  const open = !!occ
  const cur = occ?.amount.currency ?? 'USD'
  const parsed = amt ? parseAmount(amt, cur) : null
  const m = useMutation({
    mutationFn: () => api.occConfirm(occ!.id, date, occ!.variable || amt ? parsed : null),
    onSuccess: () => { toast('success', occ?.kind === 'income' ? 'Income recorded.' : 'Payment recorded in your ledger.'); void qc.invalidateQueries(); setAmt(''); onClose() },
  })
  const bad = !isValidIsoDate(date) || (occ?.variable && !parsed) || (!!amt && (!parsed || parsed.minor.startsWith('-') || parsed.minor === '0'))
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title={occ ? `Record ${occ.kind === 'income' ? 'income' : 'payment'}: ${occ.name}` : ''} description="This creates a real transaction. Nothing is sent to your bank.">
      {occ && <div className="space-y-3">
        <Field label="Date it actually happened"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label={`Amount (${cur})`} hint={occ.variable ? 'This bill varies: enter the actual amount.' : `Expected ${formatMoney(occ.amount)}. Leave blank to use it.`}><Input inputMode="decimal" className="num text-right" placeholder={minorToDecimal(occ.amount.minor, exponentOf(cur))} value={amt} onChange={(e) => setAmt(e.target.value)} autoFocus /></Field>
        <ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!!bad || m.isPending} onClick={() => m.mutate()}>Record transaction</Button></div>
      </div>}
    </Dialog>
  )
}

function Snooze({ occ, onClose }: { occ: Occurrence | null; onClose: () => void }) {
  const qc = useQueryClient()
  const [until, setUntil] = useState(addDays(today(), 3))
  const m = useMutation({ mutationFn: () => api.occSnooze(occ!.id, until), onSuccess: () => { void qc.invalidateQueries({ queryKey: ['bills'] }); onClose() } })
  return (
    <Dialog open={!!occ} onOpenChange={(o) => !o && onClose()} title="Snooze reminder" description="Hide the reminder until the chosen date. The bill is not skipped or paid.">
      <div className="space-y-3"><Field label="Remind me again on"><Input type="date" value={until} onChange={(e) => setUntil(e.target.value)} /></Field><ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!isValidIsoDate(until) || m.isPending} onClick={() => m.mutate()}>Snooze</Button></div></div>
    </Dialog>
  )
}

function Calendar() {
  const [ym, setYm] = useState(currentYm())
  const first = `${ym}-01`
  const [y = 0, mo = 1] = ym.split('-').map(Number)
  const last = `${ym}-${String(new Date(y, mo, 0).getDate()).padStart(2, '0')}`
  const q = useBills(first, last)
  const [sel, setSel] = useState<string | null>(null)
  const byDay = useMemo(() => { const m = new Map<string, Occurrence[]>(); for (const o of q.data ?? []) m.set(o.due_date, [...(m.get(o.due_date) ?? []), o]); return m }, [q.data])
  const lead = (new Date(y, mo - 1, 1).getDay() + 6) % 7 // Monday-first
  const days = new Date(y, mo, 0).getDate()
  const cells = [...Array<null>(lead).fill(null), ...Array.from({ length: days }, (_, i) => i + 1)]
  const t = today()
  return (
    <div>
      <div className="mb-3 flex items-center gap-2"><Button size="sm" onClick={() => setYm(ymAdd(ym, -1))}>‹</Button><span className="min-w-40 text-center font-medium">{ymLabel(ym)}</span><Button size="sm" onClick={() => setYm(ymAdd(ym, 1))}>›</Button><Button size="sm" variant="ghost" onClick={() => setYm(currentYm())}>Today</Button></div>
      <div className="grid grid-cols-7 gap-1 text-xs" role="grid" aria-label={`Calendar ${ymLabel(ym)}`}>
        {['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map((d) => <div key={d} role="columnheader" className="px-1 py-1 text-center font-medium text-muted">{d}</div>)}
        {cells.map((d, i) => {
          if (!d) return <div key={`e${i}`} />
          const iso = `${ym}-${String(d).padStart(2, '0')}`
          const items = byDay.get(iso) ?? []
          return (
            <button key={iso} role="gridcell" onClick={() => setSel(iso)} aria-label={`${iso}: ${items.length} item${items.length === 1 ? '' : 's'}`} aria-selected={sel === iso}
              className={`min-h-20 rounded-md border p-1.5 text-left ${iso === t ? 'border-accent' : 'border-border'} ${sel === iso ? 'bg-accentsoft/40' : 'bg-panel hover:bg-panel2'}`}>
              <div className="num mb-1 text-muted">{d}</div>
              {items.slice(0, 3).map((o) => <div key={o.id} className={`truncate rounded px-1 ${o.status !== 'pending' ? 'text-muted line-through' : o.overdue ? 'bg-dangersoft text-danger' : o.kind === 'income' ? 'bg-accentsoft text-accent' : 'bg-panel2'}`}>{o.kind === 'income' ? '+' : ''}{o.name}</div>)}
              {items.length > 3 && <div className="text-muted">+{items.length - 3} more</div>}
            </button>
          )
        })}
      </div>
      {sel && (
        <Card className="mt-3 p-3 text-sm"><h3 className="mb-2 flex items-center gap-2 font-medium"><CalendarDays size={14} /> {sel}</h3>
          {(byDay.get(sel) ?? []).length === 0 ? <p className="text-muted">Nothing scheduled.</p> : (byDay.get(sel) ?? []).map((o) => <div key={o.id} className="flex justify-between border-t border-border py-1"><span>{o.name} <Badge tone={o.status === 'posted' ? 'good' : o.status === 'skipped' ? 'neutral' : o.overdue ? 'bad' : 'info'}>{o.status === 'pending' && o.overdue ? 'overdue' : o.status}</Badge></span><span className="num">{formatMoney(o.amount)}</span></div>)}</Card>
      )}
    </div>
  )
}

function Schedules() {
  const q = useQuery({ queryKey: ['schedules'], queryFn: () => api.schedules(false) })
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const [dlg, setDlg] = useState<{ prefill?: Partial<FormState> } | null>(null)
  const [price, setPrice] = useState<Schedule | null>(null)
  const status = useMutation({ mutationFn: (a: { id: number; status: string }) => api.scheduleStatus(a.id, a.status, today()), onSuccess: () => void qc.invalidateQueries(), onError: (e: Error) => toast('error', e.message) })
  return (
    <div>
      <div className="mb-3 flex justify-end"><Button variant="primary" onClick={() => setDlg({})}><Plus size={16} /> New schedule</Button></div>
      {q.isLoading && <Spinner />}
      <Card className="divide-y divide-border">
        {(q.data ?? []).length === 0 && !q.isLoading && <p className="p-6 text-center text-muted">No schedules yet.</p>}
        {(q.data ?? []).map((s) => (
          <div key={s.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm">
            <div className="min-w-48 flex-1"><div className="font-medium">{s.name} {s.is_subscription && <Badge tone="info">subscription</Badge>} {s.status === 'paused' && <Badge tone="warn">paused</Badge>}</div><div className="text-xs text-muted">{freqLabel(s.frequency)}{s.frequency === 'custom' ? ` (every ${s.every_n} ${s.custom_unit})` : ''} · from {s.anchor_date}{s.end_date ? ` until ${s.end_date}` : ''} · {s.kind}</div></div>
            <span className="num w-28 text-right">{formatMoney(s.amount)}{s.variable ? '*' : ''}</span>
            <div className="flex gap-1">
              {s.is_subscription && <Button size="sm" onClick={() => setPrice(s)}><TrendingUp size={14} /> Price change</Button>}
              {s.status === 'active' ? <Button size="sm" onClick={() => status.mutate({ id: s.id, status: 'paused' })}><Pause size={14} /> Pause</Button> : <Button size="sm" onClick={() => status.mutate({ id: s.id, status: 'active' })}><Play size={14} /> Resume</Button>}
              <Button size="sm" variant="ghost" aria-label={`Cancel ${s.name}`} onClick={() => status.mutate({ id: s.id, status: 'cancelled' })}><Ban size={14} /> Cancel</Button>
            </div>
          </div>
        ))}
      </Card>
      <p className="mt-2 text-xs text-muted">* amount varies; you enter the actual amount when recording it. Pausing or cancelling removes only future reminders; recorded transactions are kept.</p>
      <ScheduleDialog open={!!dlg} onClose={() => setDlg(null)} prefill={dlg?.prefill} />
      <PriceDialog s={price} onClose={() => setPrice(null)} />
    </div>
  )
}

interface FormState { name: string; kind: string; account: string; to: string; category: string; payee: string; amount: string; variable: boolean; frequency: string; every: string; unit: string; anchor: string; end: string; auto: boolean; reminder: string; sub: boolean; business: boolean }
const blank = (): FormState => ({ name: '', kind: 'expense', account: '', to: '', category: '', payee: '', amount: '', variable: false, frequency: 'monthly', every: '2', unit: 'week', anchor: today(), end: '', auto: false, reminder: '3', sub: false, business: false })

export function ScheduleDialog({ open, onClose, prefill }: { open: boolean; onClose: () => void; prefill?: Partial<FormState> }) {
  const qc = useQueryClient(); const toast = useSession((s) => s.toast)
  const accounts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false), enabled: open })
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false), enabled: open })
  const [f, setF] = useState<FormState>(blank())
  const [lastOpen, setLastOpen] = useState(false)
  if (open !== lastOpen) { setLastOpen(open); if (open) setF({ ...blank(), ...prefill }) }
  const set = <K extends keyof FormState>(k: K, v: FormState[K]) => setF((x) => ({ ...x, [k]: v }))
  const acct = accounts.data?.accounts.find((a) => String(a.id) === f.account)
  const cur = acct?.currency ?? 'USD'
  const amount = parseAmount(f.amount, cur)
  const catKind = f.kind === 'income' ? 'income' : 'expense'
  const err = !f.name.trim() ? 'Enter a name.' : !acct ? 'Choose an account.' : !amount || amount.minor.startsWith('-') || amount.minor === '0' ? 'Enter a positive amount.' : f.kind === 'transfer' ? (!f.to ? 'Choose the destination account.' : null) : !f.category ? 'Choose a category.' : !isValidIsoDate(f.anchor) ? 'Enter the first due date.' : f.end && !isValidIsoDate(f.end) ? 'Enter a valid end date.' : null
  const m = useMutation({
    mutationFn: () => api.scheduleCreate({ name: f.name, kind: f.kind, account_id: Number(f.account), to_account_id: f.kind === 'transfer' ? Number(f.to) : null, category_id: f.kind === 'transfer' ? null : Number(f.category), payee: f.payee, amount: amount!, variable: f.variable, frequency: f.frequency, every_n: f.frequency === 'custom' ? Number(f.every) : 1, custom_unit: f.frequency === 'custom' ? f.unit : null, anchor_date: f.anchor, end_date: f.end || null, auto_post: f.auto && !f.variable, reminder_days: Number(f.reminder) || 0, is_subscription: f.sub, classification: f.business ? 'business' : 'personal', memo: '' } satisfies NewSchedule),
    onSuccess: () => { toast('success', 'Schedule created. Reminders appear under Upcoming.'); void qc.invalidateQueries(); onClose() },
  })
  const real = (accounts.data?.accounts ?? [])
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="New schedule" wide description="Plans a recurring bill, income or transfer. Nothing is posted until you record it (or approve auto-post).">
      <form className="grid gap-3 sm:grid-cols-2" onSubmit={(e) => { e.preventDefault(); if (!err) m.mutate() }}>
        <Field label="Name"><Input value={f.name} onChange={(e) => set('name', e.target.value)} autoFocus /></Field>
        <Field label="Type"><Select value={f.kind} onChange={(e) => { set('kind', e.target.value); set('category', '') }}><option value="expense">Bill / expense</option><option value="income">Income</option><option value="transfer">Transfer (savings, card or loan payment)</option></Select></Field>
        <Field label={f.kind === 'income' ? 'Paid into' : 'Pay from'}><Select value={f.account} onChange={(e) => set('account', e.target.value)}><option value="">Select…</option>{real.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}</Select></Field>
        {f.kind === 'transfer' ? <Field label="To account"><Select value={f.to} onChange={(e) => set('to', e.target.value)}><option value="">Select…</option>{real.filter((a) => String(a.id) !== f.account && a.currency === acct?.currency).map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</Select></Field>
          : <Field label="Category"><Select value={f.category} onChange={(e) => set('category', e.target.value)}><option value="">Select…</option>{(cats.data ?? []).filter((c) => c.kind === catKind && !c.is_system).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>}
        <Field label="Payee"><Input value={f.payee} onChange={(e) => set('payee', e.target.value)} /></Field>
        <Field label={`Amount (${cur})`}><Input inputMode="decimal" className="num text-right" value={f.amount} onChange={(e) => set('amount', e.target.value)} /></Field>
        <Field label="Repeats"><Select value={f.frequency} onChange={(e) => set('frequency', e.target.value)}>{FREQ.map(([k, l]) => <option key={k} value={k}>{l}</option>)}</Select></Field>
        {f.frequency === 'custom' && <div className="grid grid-cols-2 gap-2"><Field label="Every"><Input type="number" min={1} max={366} value={f.every} onChange={(e) => set('every', e.target.value)} /></Field><Field label="Unit"><Select value={f.unit} onChange={(e) => set('unit', e.target.value)}><option value="day">days</option><option value="week">weeks</option><option value="month">months</option><option value="year">years</option></Select></Field></div>}
        <Field label="First due date" hint="Month-end dates clamp to the last day (Jan 31 → Feb 28 → Mar 31)."><Input type="date" value={f.anchor} onChange={(e) => set('anchor', e.target.value)} /></Field>
        <Field label="Ends (optional)"><Input type="date" value={f.end} onChange={(e) => set('end', e.target.value)} /></Field>
        <Field label="Remind me (days before)"><Input type="number" min={0} max={60} value={f.reminder} onChange={(e) => set('reminder', e.target.value)} /></Field>
        <div className="flex flex-col gap-1.5 pt-1 text-sm sm:col-span-2">
          <label className="flex items-center gap-2"><input type="checkbox" checked={f.variable} onChange={(e) => set('variable', e.target.checked)} /> Amount varies (I enter the actual amount each time)</label>
          <label className="flex items-center gap-2"><input type="checkbox" checked={f.auto && !f.variable} disabled={f.variable} onChange={(e) => set('auto', e.target.checked)} /> Auto-post when due — records the transaction automatically (I have approved this)</label>
          <label className="flex items-center gap-2"><input type="checkbox" checked={f.sub} onChange={(e) => set('sub', e.target.checked)} /> This is a subscription</label>
          <label className="flex items-center gap-2"><input type="checkbox" checked={f.business} onChange={(e) => set('business', e.target.checked)} /> Business</label>
        </div>
        {m.isError || m.isSuccess ? null : null}
        <div className="sm:col-span-2"><ErrorNote error={m.error} /></div>
        {err && <p className="text-xs text-muted sm:col-span-2">{err}</p>}
        <div className="flex justify-end gap-2 sm:col-span-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" type="submit" disabled={!!err || m.isPending}>Create schedule</Button></div>
      </form>
    </Dialog>
  )
}

function PriceDialog({ s, onClose }: { s: Schedule | null; onClose: () => void }) {
  const qc = useQueryClient()
  const [date, setDate] = useState(today()); const [amt, setAmt] = useState('')
  const parsed = s ? parseAmount(amt, s.amount.currency) : null
  const m = useMutation({ mutationFn: () => api.schedulePrice(s!.id, date, parsed!), onSuccess: () => { void qc.invalidateQueries(); setAmt(''); onClose() } })
  return (
    <Dialog open={!!s} onOpenChange={(o) => !o && onClose()} title={s ? `Price change: ${s.name}` : ''} description="Records a new price from a date. Earlier reminders keep the old price.">
      {s && <div className="space-y-3"><Field label="Effective from"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label={`New amount (${s.amount.currency})`} hint={`Current: ${formatMoney(s.amount)}`}><Input inputMode="decimal" className="num text-right" value={amt} onChange={(e) => setAmt(e.target.value)} autoFocus /></Field>
        <ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!parsed || parsed.minor.startsWith('-') || !isValidIsoDate(date) || m.isPending} onClick={() => m.mutate()}>Save price</Button></div></div>}
    </Dialog>
  )
}

function Subscriptions() {
  const q = useQuery({ queryKey: ['subscriptions', today()], queryFn: () => api.subscriptions(today()) })
  const d = q.data
  if (q.isLoading) return <Spinner />
  if (!d) return <ErrorNote error={q.error} />
  return (
    <div className="space-y-4">
      <div className="grid gap-3 sm:grid-cols-3">
        <Card className="p-3"><div className="text-xs text-muted">Monthly cost</div><div className="num text-xl font-semibold">{formatMoney(d.monthly_total)}</div></Card>
        <Card className="p-3"><div className="text-xs text-muted">Annualized cost</div><div className="num text-xl font-semibold">{formatMoney(d.annual_total)}</div></Card>
        <Card className="p-3"><div className="text-xs text-muted">Renewals in the next 30 days</div><div className="num text-xl font-semibold">{d.renewals_next_30_days}</div></Card>
      </div>
      {d.missing_rates.length > 0 && <p className="rounded-md bg-warnsoft px-3 py-2 text-sm text-warn">No exchange rate for {d.missing_rates.join(', ')}; those subscriptions are not in the totals.</p>}
      {d.duplicates.map((g) => <p key={g.schedule_ids.join('-')} className="rounded-md bg-warnsoft px-3 py-2 text-sm text-warn">Possible duplicate: {g.names.join(' and ')} ({g.reason}).</p>)}
      <Card className="overflow-x-auto"><table className="w-full text-sm"><caption className="sr-only">Active subscriptions</caption>
        <thead className="bg-panel2 text-xs text-muted"><tr><th className="px-3 py-2 text-left">Subscription</th><th className="px-2 text-left">Repeats</th><th className="px-2 text-right">Price</th><th className="px-2 text-right">Per month</th><th className="px-2 text-right">Per year</th><th className="px-2 text-left">Next renewal</th><th className="px-2 text-left">Price history</th></tr></thead>
        <tbody>{d.rows.length === 0 && <tr><td colSpan={7} className="p-4 text-center text-muted">No subscriptions yet. Mark a schedule as a subscription.</td></tr>}
          {d.rows.map((r) => (
            <tr key={r.schedule_id} className="border-t border-border"><td className="px-3 py-1.5 font-medium">{r.name}</td><td className="px-2">{freqLabel(r.frequency)}</td><td className="num px-2 text-right">{formatMoney(r.amount)}</td><td className="num px-2 text-right">{formatMoney(r.monthly)}</td><td className="num px-2 text-right">{formatMoney(r.annual)}</td><td className="num px-2">{r.next_due ?? '—'}</td>
              <td className="px-2">{r.latest_increase_pct ? <Badge tone="warn">▲ +{r.latest_increase_pct}%</Badge> : r.price_changes.length ? <Badge>changed</Badge> : <span className="text-muted">—</span>}</td></tr>
          ))}</tbody></table></Card>
    </div>
  )
}

function Detected() {
  const q = useQuery({ queryKey: ['detected', today()], queryFn: () => api.detectRecurring(today()) })
  const [dlg, setDlg] = useState<Partial<FormState> | null>(null)
  const accounts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const use = (c: RecurringCandidate) => setDlg({ name: c.payee, kind: 'expense', account: String(c.account_id), category: String(c.category_id), payee: c.payee, amount: minorToDecimal(c.typical_amount.minor, exponentOf(c.typical_amount.currency)), variable: c.variable, frequency: c.frequency, anchor: c.next_due, sub: c.frequency === 'monthly' || c.frequency === 'annual' })
  void accounts
  if (q.isLoading) return <Spinner />
  return (
    <div>
      <p className="mb-3 text-sm text-muted">Payees you paid at regular intervals at least three times, with no schedule yet. These are suggestions only — nothing is created until you confirm.</p>
      <Card className="divide-y divide-border">
        {(q.data ?? []).length === 0 && <p className="p-6 text-center text-muted">No new recurring payments detected.</p>}
        {(q.data ?? []).map((c) => (
          <div key={c.payee} className="flex flex-wrap items-center gap-3 px-4 py-2.5 text-sm">
            <div className="min-w-48 flex-1"><div className="font-medium">{c.payee}</div><div className="text-xs text-muted">{freqLabel(c.frequency)} · {c.occurrences} payments · last {c.last_date} · next expected {c.next_due}</div></div>
            <span className="num">{formatMoney(c.typical_amount)}{c.variable ? ' (varies)' : ''}</span>
            <Button size="sm" onClick={() => use(c)}>Create schedule…</Button>
          </div>
        ))}
      </Card>
      <ScheduleDialog open={!!dlg} onClose={() => setDlg(null)} prefill={dlg ?? undefined} />
    </div>
  )
}
