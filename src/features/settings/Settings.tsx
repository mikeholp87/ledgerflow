import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { today, isValidIsoDate } from '@/lib/dates'
import { Button, Card, ErrorNote, Field, Input, Select } from '@/components/ui'
import { useSession } from '@/stores/session'
import { useUi } from '@/stores/ui'

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return <Card className="mb-4 p-5"><h2 className="mb-3 font-medium">{title}</h2><div className="space-y-4">{children}</div></Card>
}

export function Settings() {
  const ui = useUi()
  const { workspace, toast, lock } = useSession()
  const qc = useQueryClient()
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settingsGet })
  const info = useQuery({ queryKey: ['appinfo'], queryFn: api.appInfo })
  const s = settings.data ?? {}
  const setSetting = useMutation({ mutationFn: (kv: [string, string]) => api.settingsSet(kv[0], kv[1]), onSuccess: () => void qc.invalidateQueries({ queryKey: ['settings'] }), onError: (e: Error) => toast('error', e.message) })

  return (
    <div className="h-full overflow-y-auto p-6"><div className="max-w-3xl">
      <h1 className="mb-4 text-xl font-semibold">Settings</h1>
      <Section title="Appearance">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Theme"><Select value={ui.theme} onChange={(e) => ui.set({ theme: e.target.value as 'system' | 'light' | 'dark' })}><option value="system">Match system</option><option value="light">Light</option><option value="dark">Dark</option></Select></Field>
          <Field label="Table density"><Select value={ui.density} onChange={(e) => ui.set({ density: e.target.value as 'comfortable' | 'compact' })}><option value="comfortable">Comfortable</option><option value="compact">Compact</option></Select></Field>
          <Field label={`Font size (${Math.round(ui.fontScale * 100)}%)`}><input type="range" min={0.85} max={1.4} step={0.05} value={ui.fontScale} onChange={(e) => ui.set({ fontScale: Number(e.target.value) })} className="w-full" /></Field>
          <label className="flex items-center gap-2 pt-6 text-sm"><input type="checkbox" checked={ui.reduceMotion} onChange={(e) => ui.set({ reduceMotion: e.target.checked })} /> Reduce motion</label>
        </div>
      </Section>
      <Section title="Security">
        <Field label="Auto-lock after inactivity (minutes, 0 = never)">
          <Input type="number" min={0} max={1440} className="w-32" defaultValue={s.autolock_minutes ?? '15'} key={s.autolock_minutes} onBlur={(e) => setSetting.mutate(['autolock_minutes', String(Math.max(0, Math.floor(Number(e.target.value) || 0)))])} />
        </Field>
        <PassphraseForm />
        <Button onClick={async () => { await api.vaultLock(); lock(); qc.clear() }}>Lock vault now</Button>
        <p className="text-xs text-muted">The vault is encrypted with SQLCipher. A forgotten passphrase cannot be recovered. OS keyring auto-unlock is not enabled.</p>
      </Section>
      <Section title="Backup">
        <BackupSection />
        <label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={s.auto_backup !== 'off'} onChange={(e) => setSetting.mutate(['auto_backup', e.target.checked ? 'on' : 'off'])} /> Automatic daily backup when the vault is opened</label>
        <Field label="Keep this many automatic backups"><Input type="number" min={1} max={365} className="w-32" defaultValue={s.backup_retention ?? '14'} key={s.backup_retention} onBlur={(e) => setSetting.mutate(['backup_retention', String(Math.min(365, Math.max(1, Math.floor(Number(e.target.value) || 14))))])} /></Field>
        <Field label="Backup folder" hint={`Default: a “backups” folder next to the vault. Only files named ledgerflow-*.lfbackup are ever pruned.`}>
          <div className="flex gap-2"><Input readOnly value={s.backup_dir ?? 'Default (next to vault)'} /><Button onClick={async () => { const p = await api.chooseFile('backup_dir'); if (p) setSetting.mutate(['backup_dir', p]) }}>Choose…</Button></div>
        </Field>
        <p className="text-xs text-muted">Last backup: {s.last_backup_at ? new Date(s.last_backup_at).toLocaleString() : 'never'}. To restore, lock the vault and choose “Restore a backup”.</p>
      </Section>
      <Section title="Categories & payees"><Categories /></Section>
      <Section title="Exchange rates"><RateForm /></Section>
      <Section title="Maintenance"><Maintenance /></Section>
      <Section title="About">
        <p className="text-sm">LedgerFlow {info.data?.version} · {info.data?.os} · workspace “{workspace?.name}”</p>
        <p className="text-xs text-muted">No telemetry, no accounts, no background network traffic. Licensed MIT.</p>
      </Section>
    </div></div>
  )
}

function PassphraseForm() {
  const toast = useSession((s) => s.toast)
  const [cur, setCur] = useState(''); const [n1, setN1] = useState(''); const [n2, setN2] = useState('')
  const m = useMutation({ mutationFn: () => api.changePassphrase(cur, n1), onSuccess: () => { toast('success', 'Passphrase changed. Make a new backup.'); setCur(''); setN1(''); setN2('') } })
  const err = n1 && n1.length < 12 ? 'At least 12 characters.' : n2 && n1 !== n2 ? 'Does not match.' : null
  return (
    <form className="grid gap-3 sm:grid-cols-3" onSubmit={(e) => { e.preventDefault(); if (!err && cur && n1) m.mutate() }}>
      <Field label="Current passphrase"><Input type="password" autoComplete="current-password" value={cur} onChange={(e) => setCur(e.target.value)} /></Field>
      <Field label="New passphrase" error={err && n1.length < 12 ? err : null}><Input type="password" autoComplete="new-password" value={n1} onChange={(e) => setN1(e.target.value)} /></Field>
      <Field label="Confirm new" error={err && n1.length >= 12 ? err : null}><Input type="password" autoComplete="new-password" value={n2} onChange={(e) => setN2(e.target.value)} /></Field>
      <div className="sm:col-span-3"><ErrorNote error={m.error} /><Button type="submit" disabled={!!err || !cur || n1.length < 12 || m.isPending}>Change passphrase</Button></div>
    </form>
  )
}

function BackupSection() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const now = useMutation({ mutationFn: () => api.backupCreate(null), onSuccess: (r) => { toast('success', `Backup verified: ${r.path}`); void qc.invalidateQueries({ queryKey: ['settings'] }) } })
  const as = useMutation({ mutationFn: async () => { const p = await api.chooseFile('save_backup'); if (!p) return null; return api.backupCreate(p.endsWith('.lfbackup') ? p : p + '.lfbackup') }, onSuccess: (r) => { if (r) { toast('success', `Backup verified: ${r.path}`); void qc.invalidateQueries({ queryKey: ['settings'] }) } } })
  return (<div className="space-y-2"><div className="flex gap-2"><Button variant="primary" disabled={now.isPending} onClick={() => now.mutate()}>Back up now</Button><Button disabled={as.isPending} onClick={() => as.mutate()}>Back up to…</Button></div><ErrorNote error={now.error ?? as.error} /></div>)
}

function RateForm() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const cur = useQuery({ queryKey: ['currencies'], queryFn: api.currencies })
  const ws = useSession((s) => s.workspace)
  const [base, setBase] = useState('USD'); const [quote, setQuote] = useState(ws?.reporting_currency === 'USD' ? 'THB' : (ws?.reporting_currency ?? 'EUR'))
  const [rate, setRate] = useState(''); const [date, setDate] = useState(today())
  const bad = !/^\d+(\.\d+)?$/.test(rate) || Number(rate) <= 0 || base === quote || !isValidIsoDate(date)
  const m = useMutation({ mutationFn: () => api.rateSet(base, quote, rate, date), onSuccess: () => { toast('success', 'Rate saved.'); setRate(''); void qc.invalidateQueries() } })
  const opts = (cur.data ?? []).map((c) => <option key={c.code}>{c.code}</option>)
  return (
    <form className="grid gap-3 sm:grid-cols-5" onSubmit={(e) => { e.preventDefault(); if (!bad) m.mutate() }}>
      <Field label="1 unit of"><Select value={base} onChange={(e) => setBase(e.target.value)}>{opts}</Select></Field>
      <Field label="equals"><Input inputMode="decimal" className="num" value={rate} onChange={(e) => setRate(e.target.value)} placeholder="35.4217" /></Field>
      <Field label="of"><Select value={quote} onChange={(e) => setQuote(e.target.value)}>{opts}</Select></Field>
      <Field label="Effective date"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
      <div className="flex items-end"><Button type="submit" disabled={bad || m.isPending}>Save rate</Button></div>
      <p className="text-xs text-muted sm:col-span-5">Rates are manual and dated; balances in other currencies are excluded (and flagged) until a rate exists. Historical views use the rate in effect on that date.</p>
      <div className="sm:col-span-5"><ErrorNote error={m.error} /></div>
    </form>
  )
}

function Maintenance() {
  const [res, setRes] = useState<string[] | null>(null)
  const m = useMutation({ mutationFn: api.integrityCheck, onSuccess: setRes })
  return (
    <div className="space-y-2">
      <Button disabled={m.isPending} onClick={() => m.mutate()}>Run integrity check</Button>
      <ErrorNote error={m.error} />
      {res && (res.length === 0 ? <p className="text-sm text-accent">✓ Database structure, encryption pages, foreign keys and ledger balance all verified.</p> : <ul className="list-disc pl-5 text-sm text-danger">{res.map((r) => <li key={r}>{r}</li>)}</ul>)}
    </div>
  )
}

function Categories() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const payees = useQuery({ queryKey: ['payees'], queryFn: api.payees })
  const [name, setName] = useState(''); const [kind, setKind] = useState<'expense' | 'income'>('expense'); const [parent, setParent] = useState('')
  const [from, setFrom] = useState(''); const [into, setInto] = useState('')
  const [pFrom, setPFrom] = useState(''); const [pInto, setPInto] = useState('')
  const refresh = () => void qc.invalidateQueries()
  const add = useMutation({ mutationFn: () => api.categoryCreate(name, kind, parent ? Number(parent) : null), onSuccess: () => { toast('success', 'Category added.'); setName(''); refresh() } })
  const merge = useMutation({ mutationFn: () => api.categoryMerge(Number(from), Number(into)), onSuccess: (n) => { toast('success', `Merged. ${n} transactions moved; each keeps a history snapshot and the old category is archived.`); setFrom(''); setInto(''); refresh() } })
  const pmerge = useMutation({ mutationFn: () => api.payeeMerge(Number(pFrom), Number(pInto)), onSuccess: (n) => { toast('success', `Payees merged (${n} transactions updated).`); setPFrom(''); setPInto(''); refresh() } })
  const usable = (cats.data ?? []).filter((c) => !c.is_system)
  const parents = usable.filter((c) => c.kind === kind)
  const sameKind = usable.find((c) => String(c.id) === from)?.kind
  return (
    <>
      <div className="grid gap-3 sm:grid-cols-4">
        <Field label="New category" className="sm:col-span-2"><Input value={name} onChange={(e) => setName(e.target.value)} /></Field>
        <Field label="Kind"><Select value={kind} onChange={(e) => { setKind(e.target.value as 'income' | 'expense'); setParent('') }}><option value="expense">Expense</option><option value="income">Income</option></Select></Field>
        <Field label="Parent (optional)"><Select value={parent} onChange={(e) => setParent(e.target.value)}><option value="">None</option>{parents.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
      </div>
      <Button disabled={!name.trim() || add.isPending} onClick={() => add.mutate()}>Add category</Button>
      <ErrorNote error={add.error} />
      <div className="grid gap-3 sm:grid-cols-3">
        <Field label="Merge category"><Select value={from} onChange={(e) => { setFrom(e.target.value); setInto('') }}><option value="">Select…</option>{usable.map((c) => <option key={c.id} value={c.id}>{c.name} ({c.kind})</option>)}</Select></Field>
        <Field label="into"><Select value={into} onChange={(e) => setInto(e.target.value)}><option value="">Select…</option>{usable.filter((c) => c.kind === sameKind && String(c.id) !== from).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</Select></Field>
        <div className="flex items-end"><Button disabled={!from || !into || merge.isPending} onClick={() => merge.mutate()}>Merge</Button></div>
      </div>
      <ErrorNote error={merge.error} />
      <div className="grid gap-3 sm:grid-cols-3">
        <Field label="Merge payee"><Select value={pFrom} onChange={(e) => setPFrom(e.target.value)}><option value="">Select…</option>{(payees.data ?? []).map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</Select></Field>
        <Field label="into"><Select value={pInto} onChange={(e) => setPInto(e.target.value)}><option value="">Select…</option>{(payees.data ?? []).filter((p) => String(p.id) !== pFrom).map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</Select></Field>
        <div className="flex items-end"><Button disabled={!pFrom || !pInto || pmerge.isPending} onClick={() => pmerge.mutate()}>Merge</Button></div>
      </div>
      <ErrorNote error={pmerge.error} />
    </>
  )
}
