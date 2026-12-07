import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { FolderOpen, Plus, ArchiveRestore, FlaskConical, ShieldCheck, ArrowLeft } from 'lucide-react'
import { api, type CreateVaultArgs } from '@/lib/ipc'
import { today } from '@/lib/dates'
import { parseAmount } from '@/lib/money'
import type { CurrencyInfo, BackupPreview } from '@/lib/types'
import { Button, Card, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

type Mode = 'home' | 'create' | 'open' | 'restore'

const PROFILES = [
  ['personal', 'Personal finances', 'Everyday accounts, spending and saving.'],
  ['household', 'Household budgeting', 'Shared bills, family spending, home upkeep.'],
  ['freelancer', 'Freelancer', 'Client income, equipment and business costs.'],
  ['small_business', 'Small business', 'Revenue, payroll and operating expenses.'],
  ['expat', 'International / expatriate', 'Multiple currencies and cross-border transfers.'],
] as const

const METHODS = [
  ['category', 'Category budget'], ['zero_based', 'Zero-based'], ['envelope', 'Envelope'],
  ['percentage', 'Percentage-based'], ['fifty_thirty_twenty', '50/30/20'], ['custom', 'Custom spending plan'],
] as const

const ASSET_TYPES = [['checking', 'Checking'], ['savings', 'Savings'], ['cash', 'Cash wallet'], ['e_wallet', 'E-wallet'], ['investment', 'Investment']]

function strength(p: string): { score: number; label: string } {
  let s = 0
  if (p.length >= 12) s++
  if (p.length >= 16) s++
  if (/[a-z]/.test(p) && /[A-Z]/.test(p)) s++
  if (/\d/.test(p)) s++
  if (/[^A-Za-z0-9]/.test(p)) s++
  return { score: s, label: ['Too weak', 'Weak', 'Fair', 'Good', 'Strong', 'Very strong'][s] ?? '' }
}

export function Onboarding() {
  const [mode, setMode] = useState<Mode>('home')
  const unlock = useSession((s) => s.unlock)
  const toast = useSession((s) => s.toast)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const recent = useQuery({ queryKey: ['recent'], queryFn: api.recentVaults })

  async function wrap<T>(fn: () => Promise<T>): Promise<T | undefined> {
    setBusy(true)
    setError(null)
    try {
      return await fn()
    } catch (e) {
      setError(e)
    } finally {
      setBusy(false)
    }
  }

  async function done(p: Promise<{ workspace: import('@/lib/types').WorkspaceInfo; warnings: string[] }>) {
    const r = await wrap(() => p)
    if (r) {
      r.warnings.forEach((w) => toast('error', w))
      unlock(r.workspace)
    }
  }

  return (
    <main id="main" className="flex h-full items-center justify-center overflow-y-auto p-6">
      <div className="w-full max-w-3xl">
        <header className="mb-6 flex items-center gap-3">
          <img src="/icon.png" alt="" className="h-10 w-10 rounded-lg" onError={(e) => ((e.target as HTMLImageElement).style.display = 'none')} />
          <div>
            <h1 className="text-2xl font-semibold">LedgerFlow</h1>
            <p className="text-sm text-muted">Private, offline-first finance. Your data stays in an encrypted vault on this computer.</p>
          </div>
        </header>
        {mode !== 'home' && (
          <Button variant="ghost" size="sm" className="mb-3" onClick={() => { setMode('home'); setError(null) }}>
            <ArrowLeft size={14} /> Back
          </Button>
        )}
        {mode === 'home' && (
          <div className="grid gap-3 sm:grid-cols-2">
            <Choice icon={<Plus />} title="Create a new vault" text="Start fresh with an encrypted workspace." onClick={() => setMode('create')} />
            <Choice icon={<FolderOpen />} title="Open an existing vault" text="Unlock a .lfvault file with its passphrase." onClick={() => setMode('open')} />
            <Choice icon={<ArchiveRestore />} title="Restore a backup" text="Verify a .lfbackup and restore it into a new vault." onClick={() => setMode('restore')} />
            <Choice icon={<FlaskConical />} title="Explore the demo" text="A separate vault filled with synthetic sample data." onClick={() => done(api.demoOpen())} disabled={busy} />
            <p className="sm:col-span-2 text-xs text-muted">
              Importing from other finance apps (CSV, OFX, QIF) is on the roadmap and not yet available.
            </p>
            <div className="sm:col-span-2"><ErrorNote error={error} /></div>
          </div>
        )}
        {mode === 'create' && <CreateWizard busy={busy} error={error} onSubmit={(a) => done(api.vaultCreate(a))} />}
        {mode === 'open' && (
          <OpenForm
            recent={recent.data ?? []} busy={busy} error={error}
            onSubmit={(path, pass) => done(api.vaultOpen(path, pass))}
          />
        )}
        {mode === 'restore' && <RestoreForm wrap={wrap} error={error} busy={busy} onRestored={(path, pass) => done(api.vaultOpen(path, pass))} />}
      </div>
    </main>
  )
}

function Choice({ icon, title, text, onClick, disabled }: { icon: React.ReactNode; title: string; text: string; onClick: () => void; disabled?: boolean }) {
  return (
    <button type="button" onClick={onClick} disabled={disabled} className="rounded-lg border border-border bg-panel p-4 text-left transition-colors hover:border-accent disabled:opacity-60">
      <div className="mb-2 text-accent">{icon}</div>
      <div className="font-medium">{title}</div>
      <div className="text-sm text-muted">{text}</div>
    </button>
  )
}

function CreateWizard({ onSubmit, busy, error }: { onSubmit: (a: CreateVaultArgs) => void; busy: boolean; error: unknown }) {
  const currencies = useQuery({ queryKey: ['currencies'], queryFn: api.currencies })
  const [step, setStep] = useState(0)
  const [f, setF] = useState({
    name: '', profile: 'personal', country: '', currency: 'USD', dateFormat: 'YYYY-MM-DD', fy: 1, method: 'category',
    addAccount: true, accName: 'Checking', accType: 'checking', accCurrency: '', accBalance: '0.00', accDate: today(),
    path: '', pass: '', pass2: '', ack: false,
  })
  const set = <K extends keyof typeof f>(k: K, v: (typeof f)[K]) => setF((x) => ({ ...x, [k]: v }))
  const cur = currencies.data ?? ([{ code: 'USD', exponent: 2 }] as CurrencyInfo[])
  const accCur = f.accCurrency || f.currency
  const bal = parseAmount(f.accBalance, accCur)
  const st = strength(f.pass)

  const stepErrors: (string | null)[] = [
    f.name.trim() ? null : 'Give your workspace a name.',
    null,
    !f.addAccount || (f.accName.trim() && bal) ? null : 'Enter an account name and a valid opening balance.',
    !f.path ? 'Choose where to save the vault.' : f.pass.length < 12 ? 'Passphrase must be at least 12 characters.' : f.pass !== f.pass2 ? 'Passphrases do not match.' : !f.ack ? 'Please confirm you understand the passphrase cannot be recovered.' : null,
  ]
  const steps = ['Workspace', 'Region & budgeting', 'First account', 'Security']

  async function pickPath() {
    const p = await api.chooseFile('new_vault')
    if (p) set('path', p.endsWith('.lfvault') ? p : p + '.lfvault')
  }

  function submit() {
    onSubmit({
      path: f.path, passphrase: f.pass, name: f.name, reporting_currency: f.currency, country: f.country,
      date_format: f.dateFormat, fiscal_year_start_month: f.fy, budgeting_method: f.method, profile: f.profile,
      first_account: f.addAccount && bal
        ? { name: f.accName, kind: 'asset', subtype: f.accType, currency: accCur, opening_balance: bal, opening_date: f.accDate }
        : null,
    })
  }

  return (
    <Card className="p-5">
      <ol className="mb-5 flex gap-2 text-xs" aria-label="Progress">
        {steps.map((s, i) => (
          <li key={s} aria-current={i === step ? 'step' : undefined} className={`rounded px-2 py-1 ${i === step ? 'bg-accentsoft text-accent' : 'bg-panel2 text-muted'}`}>{i + 1}. {s}</li>
        ))}
      </ol>
      {step === 0 && (
        <div className="space-y-4">
          <Field label="Workspace name"><Input value={f.name} onChange={(e) => set('name', e.target.value)} placeholder="e.g. Household finances" autoFocus /></Field>
          <fieldset>
            <legend className="mb-2 text-xs font-medium text-muted">Starter profile (adds a few extra categories; you can change everything later)</legend>
            <div className="grid gap-2 sm:grid-cols-2">
              {PROFILES.map(([id, t, d]) => (
                <label key={id} className={`cursor-pointer rounded-md border p-3 text-sm ${f.profile === id ? 'border-accent bg-accentsoft/40' : 'border-border'}`}>
                  <input type="radio" name="profile" className="sr-only" checked={f.profile === id} onChange={() => set('profile', id)} />
                  <span className="font-medium">{t}</span><br /><span className="text-muted">{d}</span>
                </label>
              ))}
            </div>
          </fieldset>
        </div>
      )}
      {step === 1 && (
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Reporting currency">
            <Select value={f.currency} onChange={(e) => set('currency', e.target.value)}>{cur.map((c) => <option key={c.code}>{c.code}</option>)}</Select>
          </Field>
          <Field label="Country or region"><Input value={f.country} onChange={(e) => set('country', e.target.value)} placeholder="Optional" /></Field>
          <Field label="Date format">
            <Select value={f.dateFormat} onChange={(e) => set('dateFormat', e.target.value)}>
              <option>YYYY-MM-DD</option><option>DD/MM/YYYY</option><option>MM/DD/YYYY</option>
            </Select>
          </Field>
          <Field label="Financial year starts in">
            <Select value={f.fy} onChange={(e) => set('fy', Number(e.target.value))}>
              {Array.from({ length: 12 }, (_, i) => <option key={i} value={i + 1}>{new Date(2000, i, 1).toLocaleString(undefined, { month: 'long' })}</option>)}
            </Select>
          </Field>
          <Field label="Preferred budgeting method" hint="Stored now; budgeting tools arrive in the next development phase." className="sm:col-span-2">
            <Select value={f.method} onChange={(e) => set('method', e.target.value)}>{METHODS.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select>
          </Field>
        </div>
      )}
      {step === 2 && (
        <div className="space-y-4">
          <label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={f.addAccount} onChange={(e) => set('addAccount', e.target.checked)} /> Add my first account now</label>
          {f.addAccount && (
            <div className="grid gap-4 sm:grid-cols-2">
              <Field label="Account name"><Input value={f.accName} onChange={(e) => set('accName', e.target.value)} /></Field>
              <Field label="Type"><Select value={f.accType} onChange={(e) => set('accType', e.target.value)}>{ASSET_TYPES.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</Select></Field>
              <Field label="Currency"><Select value={accCur} onChange={(e) => set('accCurrency', e.target.value)}>{cur.map((c) => <option key={c.code}>{c.code}</option>)}</Select></Field>
              <Field label="Opening balance" error={bal ? null : 'Enter a valid amount'}><Input inputMode="decimal" value={f.accBalance} onChange={(e) => set('accBalance', e.target.value)} className="num text-right" /></Field>
              <Field label="Balance as of"><Input type="date" value={f.accDate} onChange={(e) => set('accDate', e.target.value)} /></Field>
            </div>
          )}
          <p className="text-xs text-muted">The opening balance is recorded as a real ledger entry against an equity account, so the books always balance.</p>
        </div>
      )}
      {step === 3 && (
        <div className="space-y-4">
          <Field label="Vault file" hint="Choose a folder you back up. Do not store it in a live-synced folder while LedgerFlow is open.">
            <div className="flex gap-2">
              <Input readOnly value={f.path} placeholder="No location chosen" />
              <Button onClick={pickPath}>Choose…</Button>
            </div>
          </Field>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="Encryption passphrase" hint={f.pass ? `Strength: ${st.label}` : 'At least 12 characters. A few random words works well.'}>
              <Input type="password" autoComplete="new-password" value={f.pass} onChange={(e) => set('pass', e.target.value)} />
            </Field>
            <Field label="Confirm passphrase"><Input type="password" autoComplete="new-password" value={f.pass2} onChange={(e) => set('pass2', e.target.value)} /></Field>
          </div>
          <div className="flex gap-2 rounded-md bg-warnsoft p-3 text-sm text-warn">
            <ShieldCheck size={18} className="mt-0.5 shrink-0" />
            <label className="flex gap-2"><input type="checkbox" checked={f.ack} onChange={(e) => set('ack', e.target.checked)} className="mt-1" />
              <span>I understand that if I forget this passphrase my data <strong>cannot be recovered</strong> by anyone, including LedgerFlow.</span></label>
          </div>
        </div>
      )}
      <div className="mt-5 space-y-3">
        {stepErrors[step] && <p className="text-sm text-muted">{stepErrors[step]}</p>}
        <ErrorNote error={error} />
        <div className="flex justify-between">
          <Button variant="ghost" disabled={step === 0} onClick={() => setStep(step - 1)}>Back</Button>
          {step < 3 ? (
            <Button variant="primary" disabled={!!stepErrors[step]} onClick={() => setStep(step + 1)}>Continue</Button>
          ) : (
            <Button variant="primary" disabled={!!stepErrors[3] || busy} onClick={submit}>{busy ? <Spinner /> : null} Create encrypted vault</Button>
          )}
        </div>
      </div>
    </Card>
  )
}

function OpenForm({ recent, onSubmit, busy, error }: { recent: string[]; onSubmit: (p: string, pass: string) => void; busy: boolean; error: unknown }) {
  const [path, setPath] = useState('')
  const [pass, setPass] = useState('')
  useEffect(() => { if (!path && recent[0]) setPath(recent[0]) }, [recent, path])
  return (
    <Card className="space-y-4 p-5">
      <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); onSubmit(path, pass) }}>
        <Field label="Vault file">
          <div className="flex gap-2">
            <Input value={path} onChange={(e) => setPath(e.target.value)} placeholder="/path/to/vault.lfvault" />
            <Button onClick={async () => { const p = await api.chooseFile('open_vault'); if (p) setPath(p) }}>Browse…</Button>
          </div>
        </Field>
        {recent.length > 0 && (
          <div className="flex flex-wrap gap-2 text-xs">
            <span className="text-muted">Recent:</span>
            {recent.map((r) => <button type="button" key={r} onClick={() => setPath(r)} className="rounded bg-panel2 px-2 py-1 hover:bg-border" title={r}>{r.split(/[\\/]/).pop()}</button>)}
          </div>
        )}
        <Field label="Passphrase"><Input type="password" autoComplete="current-password" value={pass} onChange={(e) => setPass(e.target.value)} autoFocus /></Field>
        <ErrorNote error={error} />
        <Button variant="primary" type="submit" disabled={!path || !pass || busy}>{busy ? <Spinner /> : null} Unlock</Button>
      </form>
    </Card>
  )
}

function RestoreForm({ wrap, busy, error, onRestored }: { wrap: <T>(f: () => Promise<T>) => Promise<T | undefined>; busy: boolean; error: unknown; onRestored: (path: string, pass: string) => void }) {
  const [file, setFile] = useState('')
  const [pass, setPass] = useState('')
  const [preview, setPreview] = useState<BackupPreview | null>(null)
  const [dest, setDest] = useState('')
  return (
    <Card className="space-y-4 p-5">
      <Field label="Backup file (.lfbackup)">
        <div className="flex gap-2">
          <Input readOnly value={file} placeholder="No file chosen" />
          <Button onClick={async () => { const p = await api.chooseFile('open_backup'); if (p) { setFile(p); setPreview(null) } }}>Browse…</Button>
        </div>
      </Field>
      <Field label="Vault passphrase (used when the backup was made)"><Input type="password" value={pass} onChange={(e) => { setPass(e.target.value); setPreview(null) }} /></Field>
      <Button disabled={!file || !pass || busy} onClick={async () => { const p = await wrap(() => api.backupPreview(file, pass)); if (p) setPreview(p) }}>Verify & preview</Button>
      {preview && (
        <div className="space-y-3 rounded-md border border-border p-3 text-sm">
          <p><strong>{preview.workspace_name}</strong> · {preview.account_count} accounts · {preview.entry_count} transactions</p>
          <p className="text-muted">Created {new Date(preview.manifest.created_at).toLocaleString()} · integrity verified. Nothing has been changed yet.</p>
          <Field label="Restore into a new vault file">
            <div className="flex gap-2">
              <Input readOnly value={dest} placeholder="Choose a new location" />
              <Button onClick={async () => { const p = await api.chooseFile('new_vault'); if (p) setDest(p.endsWith('.lfvault') ? p : p + '.lfvault') }}>Choose…</Button>
            </div>
          </Field>
          <Button variant="primary" disabled={!dest || busy} onClick={async () => { const ok = await wrap(() => api.backupRestore(file, pass, dest, false).then(() => true)); if (ok) onRestored(dest, pass) }}>
            Restore and open
          </Button>
        </div>
      )}
      <ErrorNote error={error} />
    </Card>
  )
}
