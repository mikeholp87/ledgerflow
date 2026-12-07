import { useEffect, useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, FileUp, Undo2 } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney } from '@/lib/money'
import type { AmountCols, AmountStyle, BatchInfo, CommitResult, CsvMapping, DateFormat, Decision, ImportRow, InspectResult, RowStatus, StatementSummary } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner, Textarea } from '@/components/ui'
import { useSession } from '@/stores/session'

type Step =
  | { kind: 'pick' }
  | { kind: 'configure'; path: string; info: InspectResult }
  | { kind: 'review'; batchId: number }
  | { kind: 'done'; result: CommitResult; batch: BatchInfo }

const DECISION_LABEL: Record<Decision, string> = { import: 'Import as new', skip: 'Skip', match: 'Link to existing entry', transfer: 'Convert to transfer' }
const STATUS_LABEL: Record<RowStatus, string> = {
  new: 'New', duplicate: 'Duplicate', possible_duplicate: 'Possible duplicate', transfer_candidate: 'Possible transfer', conflict: 'Conflict', wrong_currency: 'Wrong currency',
}
const STATUS_TONE: Record<RowStatus, 'good' | 'neutral' | 'warn' | 'bad' | 'info'> = {
  new: 'good', duplicate: 'neutral', possible_duplicate: 'warn', transfer_candidate: 'info', conflict: 'bad', wrong_currency: 'bad',
}

/** Which choices make sense for a line. The backend enforces the same rules. */
export function decisionsFor(r: Pick<ImportRow, 'status' | 'external_id'>): Decision[] {
  switch (r.status) {
    case 'new': return ['import', 'skip']
    case 'possible_duplicate': return ['match', 'import', 'skip']
    case 'transfer_candidate': return ['import', 'transfer', 'skip']
    case 'duplicate': return r.external_id ? ['skip'] : ['skip', 'import']
    case 'conflict': return ['skip']
    case 'wrong_currency': return ['skip']
  }
}

export function Import() {
  const [tab, setTab] = useState<'new' | 'history'>('new')
  const [step, setStep] = useState<Step>({ kind: 'pick' })
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Import statements</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        Bring in CSV, OFX, QFX or QIF files from your bank. Nothing is posted until you review the lines and confirm, and every import can be rolled back later.
      </p>
      <div role="tablist" aria-label="Import views" className="mb-4 flex gap-1 border-b border-border">
        {([['new', 'Import a file'], ['history', 'Import history']] as const).map(([id, label]) => (
          <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}
            className={`-mb-px border-b-2 px-3 py-2 text-sm ${tab === id ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-fg'}`}>{label}</button>
        ))}
      </div>
      {tab === 'new' && (
        <>
          {step.kind === 'pick' && <PickStep onPicked={(path, info) => setStep({ kind: 'configure', path, info })} />}
          {step.kind === 'configure' && <ConfigureStep path={step.path} info={step.info} onBack={() => setStep({ kind: 'pick' })} onStaged={(batchId) => setStep({ kind: 'review', batchId })} />}
          {step.kind === 'review' && <ReviewStep batchId={step.batchId} onDone={(result, batch) => setStep({ kind: 'done', result, batch })} onClose={() => setStep({ kind: 'pick' })} />}
          {step.kind === 'done' && <DoneStep result={step.result} batch={step.batch} onAgain={() => setStep({ kind: 'pick' })} />}
        </>
      )}
      {tab === 'history' && <HistoryTab onReview={(id) => { setStep({ kind: 'review', batchId: id }); setTab('new') }} />}
    </div>
  )
}

// ------------------------------------------------------------------ step 1

function PickStep({ onPicked }: { onPicked: (path: string, info: InspectResult) => void }) {
  const toast = useSession((s) => s.toast)
  const pick = useMutation({
    mutationFn: async () => {
      const path = await api.chooseFile('open_statement')
      if (!path) return null
      return { path, info: await api.importInspect(path) }
    },
    onSuccess: (r) => { if (r) onPicked(r.path, r.info) },
    onError: (e: Error) => toast('error', e.message),
  })
  return (
    <Card className="max-w-2xl p-6">
      <h2 className="mb-2 font-medium">1. Choose a statement file</h2>
      <p className="mb-4 text-sm text-muted">Supported: CSV (you map the columns), OFX and QFX (bank downloads), QIF (bank, cash and credit-card registers). Investment statements and Quicken data files are not supported. The file is read on this computer only.</p>
      <Button variant="primary" disabled={pick.isPending} onClick={() => pick.mutate()}><FileUp size={16} /> Choose file…</Button>
      {pick.isPending && <span className="ml-3"><Spinner /></span>}
      <ErrorNote error={pick.error} />
    </Card>
  )
}

// ------------------------------------------------------------------ step 2

const colOptions = (headers: string[]) => headers.map((h, i) => <option key={i} value={i}>{`${i + 1}: ${h || '(blank)'}`}</option>)

function ColSelect({ label, value, headers, onChange, optional }: { label: string; value: number | null; headers: string[]; onChange: (v: number | null) => void; optional?: boolean }) {
  return (
    <Field label={label}>
      <Select value={value ?? ''} onChange={(e) => onChange(e.target.value === '' ? null : Number(e.target.value))}>
        {optional && <option value="">(none)</option>}
        {colOptions(headers)}
      </Select>
    </Field>
  )
}

function MappingEditor({ headers, m, onChange }: { headers: string[]; m: CsvMapping; onChange: (m: CsvMapping) => void }) {
  const set = (p: Partial<CsvMapping>) => onChange({ ...m, ...p })
  const setAmount = (mode: AmountCols['mode']) => {
    const first = 0
    set({ amount: mode === 'signed' ? { mode, col: first } : mode === 'debit_credit' ? { mode, debit_col: first, credit_col: Math.min(1, headers.length - 1) } : { mode, amount_col: first, direction_col: Math.min(1, headers.length - 1), debit_values: ['DR', 'Debit'], credit_values: ['CR', 'Credit'] } })
  }
  return (
    <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
      <ColSelect label="Date column" value={m.date_col} headers={headers} onChange={(v) => set({ date_col: v ?? 0 })} />
      <Field label="Date format">
        <Select value={m.date_format} onChange={(e) => set({ date_format: e.target.value as DateFormat })}>
          <option value="ymd">Year-month-day (2026-03-31)</option><option value="mdy">Month/day/year (03/31/2026)</option><option value="dmy">Day/month/year (31/03/2026)</option>
        </Select>
      </Field>
      <Field label="Amount layout">
        <Select value={m.amount.mode} onChange={(e) => setAmount(e.target.value as AmountCols['mode'])}>
          <option value="signed">One column (negative = money out)</option><option value="debit_credit">Separate money-out / money-in columns</option><option value="directed">Amount plus a debit/credit column</option>
        </Select>
      </Field>
      {m.amount.mode === 'signed' && <ColSelect label="Amount column" value={m.amount.col} headers={headers} onChange={(v) => set({ amount: { mode: 'signed', col: v ?? 0 } })} />}
      {m.amount.mode === 'debit_credit' && <>
        <ColSelect label="Money-out column" value={m.amount.debit_col} headers={headers} onChange={(v) => m.amount.mode === 'debit_credit' && set({ amount: { ...m.amount, debit_col: v ?? 0 } })} />
        <ColSelect label="Money-in column" value={m.amount.credit_col} headers={headers} onChange={(v) => m.amount.mode === 'debit_credit' && set({ amount: { ...m.amount, credit_col: v ?? 0 } })} />
      </>}
      {m.amount.mode === 'directed' && <>
        <ColSelect label="Amount column" value={m.amount.amount_col} headers={headers} onChange={(v) => m.amount.mode === 'directed' && set({ amount: { ...m.amount, amount_col: v ?? 0 } })} />
        <ColSelect label="Direction column" value={m.amount.direction_col} headers={headers} onChange={(v) => m.amount.mode === 'directed' && set({ amount: { ...m.amount, direction_col: v ?? 0 } })} />
        <Field label="Values meaning money out" hint="Comma separated">
          <Input value={m.amount.debit_values.join(', ')} onChange={(e) => m.amount.mode === 'directed' && set({ amount: { ...m.amount, debit_values: e.target.value.split(',').map((x) => x.trim()).filter(Boolean) } })} />
        </Field>
        <Field label="Values meaning money in" hint="Comma separated">
          <Input value={m.amount.credit_values.join(', ')} onChange={(e) => m.amount.mode === 'directed' && set({ amount: { ...m.amount, credit_values: e.target.value.split(',').map((x) => x.trim()).filter(Boolean) } })} />
        </Field>
      </>}
      <Field label="Number format">
        <Select value={m.amount_style} onChange={(e) => set({ amount_style: e.target.value as AmountStyle })}>
          <option value="dot">1,234.56</option><option value="comma">1.234,56</option><option value="auto">Detect (rejects ambiguous)</option>
        </Select>
      </Field>
      <ColSelect label="Payee / description column" value={m.payee_col} headers={headers} optional onChange={(v) => set({ payee_col: v })} />
      <ColSelect label="Memo column" value={m.memo_cols[0] ?? null} headers={headers} optional onChange={(v) => set({ memo_cols: v === null ? [] : [v] })} />
      <ColSelect label="Transaction ID column" value={m.id_col} headers={headers} optional onChange={(v) => set({ id_col: v })} />
      <ColSelect label="Check number column" value={m.check_col} headers={headers} optional onChange={(v) => set({ check_col: v })} />
      <ColSelect label="Currency column" value={m.currency_col} headers={headers} optional onChange={(v) => set({ currency_col: v })} />
      <ColSelect label="Category column (hint)" value={m.category_col} headers={headers} optional onChange={(v) => set({ category_col: v })} />
      <label className="flex items-center gap-2 pt-6 text-sm"><input type="checkbox" checked={m.invert_sign} onChange={(e) => set({ invert_sign: e.target.checked })} /> Flip signs (charges are positive in this file)</label>
    </div>
  )
}

function SummaryTable({ s }: { s: StatementSummary }) {
  return (
    <div className="mt-3">
      <p className="text-sm">
        <b>{s.transactions}</b> usable line{s.transactions === 1 ? '' : 's'}
        {s.first_date && <> from {s.first_date} to {s.last_date}</>}
        {s.error_count > 0 && <> · <span className="text-danger">{s.error_count} line{s.error_count === 1 ? '' : 's'} could not be read</span></>}
        {s.ledger_balance && <> · statement balance {formatMoney(s.ledger_balance)}{s.balance_date ? ` on ${s.balance_date}` : ''}</>}
      </p>
      {s.warnings.map((w) => <p key={w} className="mt-1 flex items-center gap-1 text-sm text-warn"><AlertTriangle size={14} /> {w}</p>)}
      {s.errors.length > 0 && (
        <details className="mt-2 text-sm"><summary className="cursor-pointer">Lines that could not be read</summary>
          <ul className="mt-1 list-disc pl-5 text-muted">{s.errors.map((e) => <li key={`${e.row_no}-${e.message}`}>Line {e.row_no}: {e.message}</li>)}</ul>
          {s.error_count > s.errors.length && <p className="pl-5 text-muted">…and {s.error_count - s.errors.length} more.</p>}
        </details>
      )}
      <table aria-label="Parsed sample" className="mt-3 w-full max-w-3xl text-sm">
        <thead><tr className="text-left text-xs text-muted"><th className="py-1">Date</th><th>Payee</th><th className="text-right">Amount</th></tr></thead>
        <tbody>{s.sample.map((r, i) => <tr key={i} className="border-t border-border"><td className="py-1">{r.date}</td><td className="truncate">{r.payee}</td><td className="num text-right">{formatMoney(r.amount)}</td></tr>)}</tbody>
      </table>
    </div>
  )
}

function ConfigureStep({ path, info, onBack, onStaged }: { path: string; info: InspectResult; onBack: () => void; onStaged: (id: number) => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const profiles = useQuery({ queryKey: ['import-profiles'], queryFn: api.importProfiles })
  const real = useMemo(() => (overview.data?.accounts ?? []).filter((a) => (a.kind === 'asset' || a.kind === 'liability') && !a.is_archived), [overview.data])
  const [accountId, setAccountId] = useState<number | null>(null)
  const [stmtIdx, setStmtIdx] = useState(0)
  const [mapping, setMapping] = useState<CsvMapping | null>(info.csv?.suggested ?? null)
  const [dateFmt, setDateFmt] = useState<DateFormat>('mdy')
  const [amtStyle, setAmtStyle] = useState<AmountStyle>('dot')
  const [profileName, setProfileName] = useState('')
  const account = real.find((a) => a.id === accountId) ?? null

  useEffect(() => { if (accountId === null && real.length) setAccountId(real[0]?.id ?? null) }, [real, accountId])
  // Prefer an account whose currency matches the statement.
  const stmtCur = info.statements[stmtIdx]?.currency ?? null
  useEffect(() => {
    if (stmtCur && account && account.currency !== stmtCur) {
      const m = real.find((a) => a.currency === stmtCur)
      if (m) setAccountId(m.id)
    }
  }, [stmtCur]) // eslint-disable-line react-hooks/exhaustive-deps

  const csvPrev = useQuery({
    queryKey: ['csv-preview', path, JSON.stringify(mapping), account?.currency],
    queryFn: () => api.importPreviewCsv(path, mapping as CsvMapping, account?.currency ?? 'USD'),
    enabled: info.format === 'csv' && mapping !== null && account !== null,
  })
  const qifPrev = useQuery({
    queryKey: ['qif-preview', path, dateFmt, amtStyle, account?.currency],
    queryFn: () => api.importInspect(path, { date_format: dateFmt, amount_style: amtStyle, currency: account?.currency ?? 'USD' }),
    enabled: info.format === 'qif' && account !== null,
  })
  const summary: StatementSummary | undefined = info.format === 'csv' ? csvPrev.data : info.format === 'qif' ? qifPrev.data?.statements[0] : info.statements[stmtIdx]
  const mismatch = !!(stmtCur && account && account.currency !== stmtCur)

  const stage = useMutation({
    mutationFn: () => api.importStage({ path, account_id: accountId as number, statement_index: info.format === 'ofx' || info.format === 'qfx' ? stmtIdx : null, csv_mapping: info.format === 'csv' ? mapping : null, date_format: info.format === 'qif' ? dateFmt : null, amount_style: info.format === 'qif' ? amtStyle : null }),
    onSuccess: (r) => {
      if (r.same_file_committed_at) toast('info', `This exact file was already imported on ${new Date(r.same_file_committed_at).toLocaleDateString()}. Lines already in the ledger are marked as duplicates.`)
      onStaged(r.batch_id)
    },
    onError: (e: Error) => toast('error', e.message),
  })
  const saveProfile = useMutation({
    mutationFn: () => api.importProfileSave(profileName.trim(), mapping as CsvMapping),
    onSuccess: () => { toast('success', 'Mapping saved'); setProfileName(''); void qc.invalidateQueries({ queryKey: ['import-profiles'] }) },
    onError: (e: Error) => toast('error', e.message),
  })

  return (
    <Card className="p-6">
      <h2 className="mb-1 font-medium">2. Check how the file is read</h2>
      <p className="mb-4 text-sm text-muted">{info.file_name} · {info.format.toUpperCase()} · {(info.size_bytes / 1024).toFixed(0)} KiB</p>
      <div className="grid max-w-3xl gap-3 sm:grid-cols-2">
        <Field label="Import into account" error={mismatch ? `This statement is in ${stmtCur}; choose an account in ${stmtCur}.` : null}>
          <Select value={accountId ?? ''} onChange={(e) => setAccountId(Number(e.target.value))}>
            {real.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}
          </Select>
        </Field>
        {info.statements.length > 1 && info.format !== 'qif' && (
          <Field label="Statement in this file">
            <Select value={stmtIdx} onChange={(e) => setStmtIdx(Number(e.target.value))}>
              {info.statements.map((s, i) => <option key={i} value={i}>{s.account_ref || `Statement ${i + 1}`} · {s.currency ?? '?'} · {s.transactions} lines</option>)}
            </Select>
          </Field>
        )}
        {info.format === 'qif' && <>
          <Field label="Date format in this file">
            <Select value={dateFmt} onChange={(e) => setDateFmt(e.target.value as DateFormat)}><option value="mdy">Month/day/year</option><option value="dmy">Day/month/year</option><option value="ymd">Year-month-day</option></Select>
          </Field>
          <Field label="Number format">
            <Select value={amtStyle} onChange={(e) => setAmtStyle(e.target.value as AmountStyle)}><option value="dot">1,234.56</option><option value="comma">1.234,56</option></Select>
          </Field>
        </>}
      </div>

      {info.format === 'csv' && mapping && info.csv && (
        <div className="mt-5">
          <h3 className="mb-2 text-sm font-medium">Column mapping</h3>
          {(profiles.data?.length ?? 0) > 0 && (
            <div className="mb-3 max-w-sm">
              <Field label="Use a saved mapping">
                <Select value="" onChange={(e) => { const p = profiles.data?.find((x) => x.id === Number(e.target.value)); if (p) setMapping({ ...p.mapping, delimiter: info.csv?.delimiter ?? p.mapping.delimiter }) }}>
                  <option value="">Choose…</option>{profiles.data?.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                </Select>
              </Field>
            </div>
          )}
          <MappingEditor headers={info.csv.headers} m={mapping} onChange={setMapping} />
          <div className="mt-3 flex max-w-md items-end gap-2">
            <Field label="Save this mapping as" className="flex-1"><Input value={profileName} onChange={(e) => setProfileName(e.target.value)} placeholder="e.g. My bank" /></Field>
            <Button disabled={!profileName.trim() || saveProfile.isPending} onClick={() => saveProfile.mutate()}>Save</Button>
          </div>
        </div>
      )}

      {(csvPrev.isFetching || qifPrev.isFetching) && <div className="mt-3"><Spinner /></div>}
      <ErrorNote error={csvPrev.error ?? qifPrev.error} />
      {summary && <SummaryTable s={summary} />}

      <div className="mt-5 flex gap-2">
        <Button onClick={onBack}>Back</Button>
        <Button variant="primary" disabled={!account || !summary || summary.transactions === 0 || mismatch || stage.isPending} onClick={() => stage.mutate()}>
          {stage.isPending ? 'Preparing…' : 'Prepare for review'}
        </Button>
      </div>
      <p className="mt-2 text-xs text-muted">Preparing a review does not change your accounts. You confirm on the next screen.</p>
    </Card>
  )
}

// ------------------------------------------------------------------ step 3

const PAGE = 200

function ReviewStep({ batchId, onDone, onClose }: { batchId: number; onDone: (r: CommitResult, b: BatchInfo) => void; onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const [filter, setFilter] = useState<string>('')
  const [limit, setLimit] = useState(PAGE)
  const batch = useQuery({ queryKey: ['import-batch', batchId], queryFn: () => api.importBatch(batchId) })
  const rows = useQuery({ queryKey: ['import-rows', batchId, filter, limit], queryFn: () => api.importRows(batchId, filter || null, 0, limit) })
  const cats = useQuery({ queryKey: ['categories', false], queryFn: () => api.categories(false) })
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const refresh = () => { void qc.invalidateQueries({ queryKey: ['import-batch', batchId] }); void qc.invalidateQueries({ queryKey: ['import-rows', batchId] }) }
  const fail = (e: Error) => toast('error', e.message)
  const setDecision = useMutation({ mutationFn: (v: { ids: number[]; d: Decision }) => api.importSetDecision(batchId, v.ids, v.d), onSuccess: refresh, onError: fail })
  const setRow = useMutation({ mutationFn: (v: { row: ImportRow; cat: number | null; tr: number | null }) => api.importSetRow(batchId, v.row.id, { payee: v.row.final_payee, category_id: v.cat, transfer_account_id: v.tr, tags: v.row.tags, classification: v.row.classification === 'business' ? 'business' : 'personal' }), onSuccess: refresh, onError: fail })
  const setBulk = useMutation({ mutationFn: (v: { ids: number[]; cat: number | null }) => api.importSetCategory(batchId, v.ids, v.cat), onSuccess: (n) => { toast('success', `Category set on ${n} line${n === 1 ? '' : 's'}`); refresh() }, onError: fail })
  const commit = useMutation({
    mutationFn: async () => ({ r: await api.importCommit(batchId), b: await api.importBatch(batchId) }),
    onSuccess: ({ r, b }) => { void qc.invalidateQueries(); onDone(r, b) },
    onError: fail,
  })
  const discard = useMutation({ mutationFn: () => api.importDiscard(batchId), onSuccess: () => { void qc.invalidateQueries({ queryKey: ['import-batches'] }); onClose() }, onError: fail })

  const b = batch.data
  const real = (overview.data?.accounts ?? []).filter((a) => (a.kind === 'asset' || a.kind === 'liability') && !a.is_archived && a.id !== b?.account_id && a.currency === b?.currency)
  const expense = (cats.data ?? []).filter((c) => c.kind === 'expense' && !c.is_archived)
  const income = (cats.data ?? []).filter((c) => c.kind === 'income' && !c.is_archived)
  const list = rows.data ?? []
  if (batch.isLoading || !b) return <Spinner />
  if (b.status !== 'staged') return <Card className="p-6"><p>This import is already {b.status.replace('_', ' ')}.</p><Button className="mt-3" onClick={onClose}>Back</Button></Card>
  const c = b.counts
  const attention = c.possible_duplicate + c.transfer_candidate + c.conflict + c.wrong_currency

  return (
    <div className="space-y-4">
      <Card className="p-4">
        <h2 className="mb-1 font-medium">3. Review and confirm</h2>
        <p className="text-sm text-muted">{b.file_name} → <b className="text-fg">{b.account_name}</b> · {c.total} line{c.total === 1 ? '' : 's'}
          {b.statement_balance && <> · statement balance {formatMoney(b.statement_balance)}{b.statement_balance_date ? ` on ${b.statement_balance_date}` : ''}</>}</p>
        <div className="mt-2 flex flex-wrap gap-2 text-sm">
          <Badge tone="good">{c.new} new</Badge>
          <Badge tone="neutral">{c.duplicate} already imported</Badge>
          {c.possible_duplicate > 0 && <Badge tone="warn">{c.possible_duplicate} possible duplicate</Badge>}
          {c.transfer_candidate > 0 && <Badge tone="info">{c.transfer_candidate} possible transfer</Badge>}
          {c.conflict > 0 && <Badge tone="bad">{c.conflict} conflict</Badge>}
          {c.wrong_currency > 0 && <Badge tone="bad">{c.wrong_currency} wrong currency</Badge>}
          {b.parse_errors.length > 0 && <Badge tone="bad">{b.parse_errors.length} unreadable</Badge>}
        </div>
        {attention > 0 && <p className="mt-2 text-sm text-warn">Lines marked possible duplicate or possible transfer need a decision; the defaults are the safe ones and nothing is silently dropped.</p>}
        <div className="mt-3 flex flex-wrap items-end gap-3">
          <Field label="Show"><Select value={filter} onChange={(e) => { setFilter(e.target.value); setLimit(PAGE) }}>
            <option value="">All lines</option>{(Object.keys(STATUS_LABEL) as RowStatus[]).map((s) => <option key={s} value={s}>{STATUS_LABEL[s]}</option>)}
          </Select></Field>
          <Field label="Category for all shown money-out lines"><Select value="" onChange={(e) => { if (e.target.value) setBulk.mutate({ ids: list.filter((r) => r.decision === 'import' && r.amount.minor.startsWith('-')).map((r) => r.id), cat: Number(e.target.value) }) }}>
            <option value="">Choose…</option>{expense.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
          </Select></Field>
          <Field label="Category for all shown money-in lines"><Select value="" onChange={(e) => { if (e.target.value) setBulk.mutate({ ids: list.filter((r) => r.decision === 'import' && !r.amount.minor.startsWith('-')).map((r) => r.id), cat: Number(e.target.value) }) }}>
            <option value="">Choose…</option>{income.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
          </Select></Field>
        </div>
      </Card>

      <Card className="overflow-x-auto">
        <table aria-label="Statement lines" className="w-full min-w-[56rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted">
            <th className="p-2">Date</th><th>Payee and memo</th><th className="text-right">Amount</th><th className="pl-4">Status</th><th>Category or transfer</th><th>What to do</th>
          </tr></thead>
          <tbody>
            {list.map((r) => {
              const sign = r.amount.minor.startsWith('-')
              const cur = r.transfer_account_id ? `a:${r.transfer_account_id}` : r.category_id ? `c:${r.category_id}` : ''
              return (
                <tr key={r.id} className={`border-b border-border align-top ${r.decision === 'skip' ? 'text-muted' : ''}`}>
                  <td className="p-2 whitespace-nowrap">{r.date}</td>
                  <td className="max-w-xs py-2"><div className="truncate font-medium" title={r.final_payee || r.payee}>{r.final_payee || r.payee || '—'}</div>
                    {r.memo && <div className="truncate text-xs text-muted" title={r.memo}>{r.memo}</div>}
                    {r.rule_name && <div className="text-xs text-muted">Rule: {r.rule_name}</div>}
                    {r.split_count > 0 && <div className="text-xs text-muted">Split into {r.split_count} categories</div>}
                  </td>
                  <td className="num whitespace-nowrap py-2 text-right">{formatMoney(r.amount)}</td>
                  <td className="py-2 pl-4"><Badge tone={STATUS_TONE[r.status]}>{STATUS_LABEL[r.status]}</Badge>
                    {r.status_detail && <div className="mt-1 max-w-[14rem] text-xs text-muted">{r.status_detail}</div>}
                    {r.matched && r.status !== 'duplicate' && <div className="mt-1 max-w-[14rem] text-xs text-muted">Existing: {r.matched.date} {r.matched.payee ?? ''} {r.matched.memo}</div>}
                  </td>
                  <td className="py-2">
                    {r.decision === 'import' && r.status !== 'wrong_currency' ? (
                      <Select aria-label={`Category or transfer for line ${r.row_no}`} className="w-48" value={cur}
                        onChange={(e) => { const v = e.target.value; setRow.mutate({ row: r, cat: v.startsWith('c:') ? Number(v.slice(2)) : null, tr: v.startsWith('a:') ? Number(v.slice(2)) : null }) }}>
                        <option value="">{sign ? 'Uncategorized' : 'Uncategorized income'}</option>
                        <optgroup label={sign ? 'Expense categories' : 'Income categories'}>{(sign ? expense : income).map((x) => <option key={x.id} value={`c:${x.id}`}>{x.name}</option>)}</optgroup>
                        <optgroup label={sign ? 'Transfer to account' : 'Transfer from account'}>{real.map((x) => <option key={x.id} value={`a:${x.id}`}>{x.name}</option>)}</optgroup>
                      </Select>
                    ) : <span className="text-xs text-muted">—</span>}
                  </td>
                  <td className="py-2 pr-2">
                    <Select aria-label={`Action for line ${r.row_no}`} className="w-52" value={r.decision} disabled={r.status === 'wrong_currency'} onChange={(e) => setDecision.mutate({ ids: [r.id], d: e.target.value as Decision })}>
                      {decisionsFor(r).map((d) => <option key={d} value={d}>{DECISION_LABEL[d]}</option>)}
                    </Select>
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
        {rows.isLoading && <div className="p-4"><Spinner /></div>}
        {list.length === limit && <div className="p-3"><Button onClick={() => setLimit(limit + PAGE)}>Show more lines</Button></div>}
        {list.length === 0 && !rows.isLoading && <p className="p-4 text-sm text-muted">No lines match this filter.</p>}
      </Card>

      <Card className="p-4">
        <p className="mb-3 text-sm">
          Confirming will add <b>{c.will_import}</b> new transaction{c.will_import === 1 ? '' : 's'}
          {c.will_match > 0 && <>, link <b>{c.will_match}</b> to existing entries (marks them cleared)</>}
          {c.will_transfer > 0 && <>, convert <b>{c.will_transfer}</b> to transfers</>}
          {c.will_skip > 0 && <>, and skip <b>{c.will_skip}</b></>}. You can roll the whole import back afterwards from Import history.
        </p>
        <div className="flex gap-2">
          <Button variant="primary" disabled={commit.isPending || c.will_import + c.will_match + c.will_transfer === 0} onClick={() => commit.mutate()}>{commit.isPending ? 'Posting…' : 'Confirm import'}</Button>
          <Button variant="secondary" disabled={discard.isPending} onClick={() => discard.mutate()}>Discard without importing</Button>
        </div>
        <ErrorNote error={commit.error} />
      </Card>
    </div>
  )
}

// ------------------------------------------------------------------ done + history

function DoneStep({ result, batch, onAgain }: { result: CommitResult; batch: BatchInfo; onAgain: () => void }) {
  const go = useSession((s) => s.go)
  return (
    <Card className="max-w-2xl p-6" role="status">
      <h2 className="mb-2 font-medium">Import complete</h2>
      <ul className="mb-3 list-disc pl-5 text-sm">
        <li>{result.imported} transaction{result.imported === 1 ? '' : 's'} added to {batch.account_name}</li>
        {result.matched > 0 && <li>{result.matched} linked to existing entries</li>}
        {result.transferred > 0 && <li>{result.transferred} converted to transfers</li>}
        <li>{result.skipped} skipped</li>
      </ul>
      {result.unresolved_transfer_candidates > 0 && <p className="mb-3 text-sm text-warn">{result.unresolved_transfer_candidates} line{result.unresolved_transfer_candidates === 1 ? ' that looked' : 's that looked'} like the other side of a transfer {result.unresolved_transfer_candidates === 1 ? 'was' : 'were'} imported as ordinary entries. Edit them in Transactions if they should be transfers.</p>}
      <div className="flex gap-2"><Button variant="primary" onClick={() => go('transactions', { accountId: batch.account_id })}>View transactions</Button><Button onClick={onAgain}>Import another file</Button></div>
    </Card>
  )
}

function HistoryTab({ onReview }: { onReview: (id: number) => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const list = useQuery({ queryKey: ['import-batches'], queryFn: api.importBatches })
  const [target, setTarget] = useState<BatchInfo | null>(null)
  const [reason, setReason] = useState('')
  const rollback = useMutation({
    mutationFn: () => api.importRollback((target as BatchInfo).id, reason),
    onSuccess: (r) => { toast('success', `Rolled back: ${r.voided} entr${r.voided === 1 ? 'y' : 'ies'} voided, ${r.restored} restored`); setTarget(null); setReason(''); void qc.invalidateQueries() },
    onError: (e: Error) => toast('error', e.message),
  })
  const discard = useMutation({ mutationFn: (id: number) => api.importDiscard(id), onSuccess: () => void qc.invalidateQueries({ queryKey: ['import-batches'] }), onError: (e: Error) => toast('error', e.message) })
  if (list.isLoading) return <Spinner />
  const rows = list.data ?? []
  if (rows.length === 0) return <p className="text-sm text-muted">No imports yet.</p>
  return (
    <>
      <Card className="overflow-x-auto">
        <table aria-label="Import history" className="w-full min-w-[44rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-2">Prepared</th><th>File</th><th>Account</th><th>Status</th><th>Result</th><th><span className="sr-only">Actions</span></th></tr></thead>
          <tbody>
            {rows.map((b) => (
              <tr key={b.id} className="border-b border-border">
                <td className="p-2 whitespace-nowrap">{new Date(b.created_at).toLocaleString()}</td>
                <td className="max-w-[14rem] truncate" title={b.file_name}>{b.file_name}</td>
                <td>{b.account_name}</td>
                <td><Badge tone={b.status === 'committed' ? 'good' : b.status === 'staged' ? 'info' : 'neutral'}>{b.status.replace('_', ' ')}</Badge></td>
                <td className="text-xs text-muted">{b.counts.will_import} new · {b.counts.will_match} linked · {b.counts.will_transfer} transfers · {b.counts.will_skip} skipped{b.rollback_reason && <div>Reason: {b.rollback_reason}</div>}</td>
                <td className="p-2 text-right whitespace-nowrap">
                  {b.status === 'staged' && <><Button size="sm" onClick={() => onReview(b.id)}>Review</Button> <Button size="sm" variant="ghost" onClick={() => discard.mutate(b.id)}>Discard</Button></>}
                  {b.status === 'committed' && <Button size="sm" onClick={() => setTarget(b)}><Undo2 size={14} /> Roll back</Button>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </Card>
      <Dialog open={target !== null} onOpenChange={(o) => { if (!o) setTarget(null) }} title={`Roll back ${target?.file_name ?? 'import'}`}
        description="Entries this import created are voided with reversing entries (history is kept). Linked entries go back to pending and converted transfers go back to how they were. Refused if anything was reconciled or edited since.">
        <Field label="Reason (recorded in the audit log)"><Textarea rows={3} value={reason} onChange={(e) => setReason(e.target.value)} /></Field>
        <ErrorNote error={rollback.error} />
        <div className="mt-4 flex justify-end gap-2"><Button onClick={() => setTarget(null)}>Cancel</Button><Button variant="danger" disabled={!reason.trim() || rollback.isPending} onClick={() => rollback.mutate()}>Roll back import</Button></div>
      </Dialog>
    </>
  )
}
