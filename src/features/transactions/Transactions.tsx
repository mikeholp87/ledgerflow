import { useEffect, useMemo, useRef, useState } from 'react'
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useVirtualizer } from '@tanstack/react-virtual'
import { createColumnHelper, flexRender, getCoreRowModel, useReactTable } from '@tanstack/react-table'
import { Copy, Pencil, Plus, Search, Undo2, X } from 'lucide-react'
import { api } from '@/lib/ipc'
import { formatMoney, isNegative } from '@/lib/money'
import type { AccountBalance, Account, RegisterRow, Status } from '@/lib/types'
import { Badge, Button, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'
import { useUi } from '@/stores/ui'

const PAGE = 200
const col = createColumnHelper<RegisterRow>()
const KIND_LABEL: Record<string, string> = { income: 'Income', expense: 'Expense', transfer: 'Transfer', opening: 'Opening', adjustment: 'Adjustment', refund: 'Refund', loan_payment: 'Loan payment', reversal: 'Reversal' }

function useDebounced<T>(v: T, ms = 250) {
  const [d, setD] = useState(v)
  useEffect(() => { const t = setTimeout(() => setD(v), ms); return () => clearTimeout(t) }, [v, ms])
  return d
}

export function Transactions() {
  const { accountId, search: initialSearch, go, openQuickAdd, toast } = useSession()
  const density = useUi((s) => s.density)
  const rowH = density === 'compact' ? 30 : 40
  const qc = useQueryClient()
  const accounts = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const list: Account[] = accounts.data?.accounts ?? []
  const current = list.find((a) => a.id === accountId) ?? list[0]
  const [search, setSearch] = useState(initialSearch)
  const [status, setStatus] = useState<'' | Status>('')
  const [from, setFrom] = useState('')
  const [to, setTo] = useState('')
  const [newestFirst, setNewestFirst] = useState(true)
  const [selected, setSelected] = useState<number | null>(null)
  const [voiding, setVoiding] = useState(false)
  const debounced = useDebounced(search)
  useEffect(() => { setSearch(initialSearch) }, [initialSearch])

  const q = useInfiniteQuery({
    queryKey: ['register', current?.id, debounced, status, from, to, newestFirst],
    enabled: !!current,
    initialPageParam: null as import('@/lib/types').Cursor | null,
    queryFn: ({ pageParam }) => api.register({ account_id: current!.id, search: debounced || null, status: status || null, from: from || null, to: to || null, newest_first: newestFirst, limit: PAGE, after: pageParam }),
    getNextPageParam: (last) => last.next,
  })
  const rows = useMemo(() => q.data?.pages.flatMap((p) => p.rows) ?? [], [q.data])
  const isLiability = current?.kind === 'liability'

  const toggleStatus = useMutation({
    mutationFn: (r: RegisterRow) => api.postingSetStatus(r.posting_id, r.status === 'cleared' ? 'pending' : 'cleared'),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ['register'] }),
    onError: (e: Error) => toast('error', e.message),
  })

  const columns = useMemo(() => [
    col.accessor('date', { header: 'Date', cell: (c) => <span className="num">{c.getValue()}</span> }),
    col.accessor((r) => r.payee ?? KIND_LABEL[r.kind], { id: 'payee', header: 'Payee', cell: (c) => <span className={c.row.original.voided ? 'line-through opacity-60' : ''}>{c.getValue()}</span> }),
    col.accessor('counter', { header: 'Category / account' }),
    col.accessor('memo', { header: 'Memo', cell: (c) => <span className="text-muted">{c.getValue()}</span> }),
    col.accessor('tags', { header: 'Tags', cell: (c) => <span className="flex gap-1 overflow-hidden">{c.getValue().map((t) => <Badge key={t}>{t}</Badge>)}</span> }),
    col.accessor('status', {
      header: 'Cleared',
      cell: (c) => {
        const r = c.row.original
        return (
          <button type="button" aria-label={`Status ${r.status}. Click to toggle cleared`} disabled={r.status === 'reconciled'}
            onClick={(e) => { e.stopPropagation(); toggleStatus.mutate(r) }} className="rounded px-1 text-xs hover:bg-panel2">
            {r.status === 'reconciled' ? <Badge tone="info">R</Badge> : r.status === 'cleared' ? <Badge tone="good">✓ C</Badge> : <Badge>—</Badge>}
          </button>
        )
      },
    }),
    col.display({ id: 'out', header: isLiability ? 'Charge' : 'Payment', cell: (c) => (isNegative(c.row.original.amount) ? <span className="num text-danger">{formatMoney({ ...c.row.original.amount, minor: c.row.original.amount.minor.slice(1) })}</span> : null) }),
    col.display({ id: 'in', header: isLiability ? 'Payment' : 'Deposit', cell: (c) => (!isNegative(c.row.original.amount) ? <span className="num text-accent">{formatMoney(c.row.original.amount)}</span> : null) }),
    col.display({ id: 'bal', header: isLiability ? 'Owed' : 'Balance', cell: (c) => {
      const b = c.row.original.running_balance
      return <span className="num font-medium">{formatMoney(isLiability ? { ...b, minor: isNegative(b) ? b.minor.slice(1) : b.minor === '0' ? '0' : '-' + b.minor } : b)}</span>
    } }),
  ], [isLiability, toggleStatus])

  const table = useReactTable({ data: rows, columns, getCoreRowModel: getCoreRowModel(), manualSorting: true })
  const tr = table.getRowModel().rows
  const scroller = useRef<HTMLDivElement>(null)
  const virt = useVirtualizer({ count: tr.length, getScrollElement: () => scroller.current, estimateSize: () => rowH, overscan: 14 })
  const items = virt.getVirtualItems()
  useEffect(() => {
    const last = items[items.length - 1]
    if (last && last.index >= tr.length - 20 && q.hasNextPage && !q.isFetchingNextPage) void q.fetchNextPage()
  }, [items, tr.length, q])

  const grid = 'grid grid-cols-[6.5rem_minmax(8rem,1.4fr)_minmax(8rem,1.2fr)_minmax(6rem,1.2fr)_minmax(5rem,0.8fr)_4.5rem_7.5rem_7.5rem_8.5rem] items-center gap-x-3 px-3'

  function onKey(e: React.KeyboardEvent) {
    if (!tr.length) return
    const idx = tr.findIndex((r) => r.original.entry_id === selected)
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const next = Math.min(tr.length - 1, Math.max(0, idx + (e.key === 'ArrowDown' ? 1 : -1)))
      setSelected(tr[next]?.original.entry_id ?? null)
      virt.scrollToIndex(next)
    } else if (e.key === 'Enter' && selected != null) openQuickAdd(selected)
  }

  return (
    <div className="flex h-full min-h-0">
      <div className="flex min-w-0 flex-1 flex-col p-4">
        <div className="mb-3 flex flex-wrap items-end gap-2">
          <Field label="Account" className="w-60">
            <Select value={current?.id ?? ''} onChange={(e) => { go('transactions', { accountId: Number(e.target.value) }); setSelected(null) }}>
              {list.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}
            </Select>
          </Field>
          <Field label="Search" className="w-64">
            <div className="relative"><Search size={14} className="absolute left-2.5 top-3 text-muted" />
              <Input id="tx-search" className="pl-8" value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Payee, memo, category, tag…" /></div>
          </Field>
          <Field label="Status"><Select value={status} onChange={(e) => setStatus(e.target.value as '' | Status)}><option value="">All</option><option value="pending">Pending</option><option value="cleared">Cleared</option><option value="reconciled">Reconciled</option></Select></Field>
          <Field label="From"><Input type="date" value={from} onChange={(e) => setFrom(e.target.value)} /></Field>
          <Field label="To"><Input type="date" value={to} onChange={(e) => setTo(e.target.value)} /></Field>
          <Button onClick={() => setNewestFirst(!newestFirst)}>{newestFirst ? 'Newest first' : 'Oldest first'}</Button>
          <div className="flex-1" />
          <Button variant="primary" onClick={() => openQuickAdd()}><Plus size={16} /> New</Button>
        </div>
        {!current ? (
          <p className="text-muted">Add an account first to start recording transactions.</p>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-border bg-panel" role="table" aria-label="Transaction register" aria-rowcount={tr.length}>
            <div role="rowgroup">
              {table.getHeaderGroups().map((hg) => (
                <div key={hg.id} role="row" className={`${grid} h-9 border-b border-border bg-panel2 text-xs font-medium text-muted`}>
                  {hg.headers.map((h) => <div key={h.id} role="columnheader" className={['out', 'in', 'bal'].includes(h.id) ? 'text-right' : ''}>{flexRender(h.column.columnDef.header, h.getContext())}</div>)}
                </div>
              ))}
            </div>
            <div ref={scroller} tabIndex={0} onKeyDown={onKey} aria-label="Transactions (use arrow keys, Enter to edit)" className="min-h-0 flex-1 overflow-auto" role="rowgroup">
              {q.isLoading ? <div className="p-6"><Spinner /></div> : tr.length === 0 ? (
                <p className="p-6 text-sm text-muted">No transactions match.</p>
              ) : (
                <div style={{ height: virt.getTotalSize(), position: 'relative' }}>
                  {items.map((v) => {
                    const row = tr[v.index]
                    if (!row) return null
                    const r = row.original
                    return (
                      <div key={row.id} role="row" aria-selected={selected === r.entry_id} onClick={() => setSelected(r.entry_id)} onDoubleClick={() => openQuickAdd(r.entry_id)}
                        className={`${grid} absolute left-0 w-full cursor-default border-b border-border/60 text-sm ${selected === r.entry_id ? 'bg-accentsoft/40' : 'hover:bg-panel2'}`}
                        style={{ height: v.size, transform: `translateY(${v.start}px)` }}>
                        {row.getVisibleCells().map((c) => (
                          <div key={c.id} role="cell" className={`truncate ${['out', 'in', 'bal'].includes(c.column.id) ? 'text-right' : ''}`}>{flexRender(c.column.columnDef.cell, c.getContext())}</div>
                        ))}
                      </div>
                    )
                  })}
                </div>
              )}
            </div>
            <div className="border-t border-border px-3 py-1.5 text-xs text-muted">
              {tr.length} loaded{q.hasNextPage ? ' · scroll for more' : ''}{q.isFetchingNextPage ? ' · loading…' : ''}
              {accounts.data && current && <BalanceNote b={accounts.data.balances.find((x) => x.account_id === current.id)} liability={isLiability} />}
            </div>
          </div>
        )}
      </div>
      {selected != null && <Detail id={selected} onClose={() => setSelected(null)} onVoid={() => setVoiding(true)} />}
      <VoidDialog open={voiding} id={selected} onClose={() => setVoiding(false)} onDone={() => setSelected(null)} />
    </div>
  )
}

function BalanceNote({ b, liability }: { b?: AccountBalance; liability: boolean }) {
  if (!b) return null
  return <span className="ml-3">Ledger {liability && b.owed ? `owed ${formatMoney(b.owed)}` : formatMoney(b.ledger)} · cleared {formatMoney(liability ? { ...b.cleared, minor: b.cleared.minor.startsWith('-') ? b.cleared.minor.slice(1) : b.cleared.minor } : b.cleared)}</span>
}

function Detail({ id, onClose, onVoid }: { id: number; onClose: () => void; onVoid: () => void }) {
  const openQuickAdd = useSession((s) => s.openQuickAdd)
  const d = useQuery({ queryKey: ['entry', id], queryFn: () => api.txGet(id) })
  const e = d.data
  return (
    <aside aria-label="Transaction details" className="w-80 shrink-0 overflow-y-auto border-l border-border bg-panel p-4 text-sm">
      <div className="mb-3 flex items-center justify-between"><h2 className="font-semibold">Transaction #{id}</h2><Button variant="ghost" size="icon" aria-label="Close details" onClick={onClose}><X size={16} /></Button></div>
      {!e ? <Spinner /> : (
        <div className="space-y-3">
          <div><div className="text-base font-medium">{e.payee ?? KIND_LABEL[e.kind]}</div><div className="num text-muted">{e.date} · {KIND_LABEL[e.kind]}</div></div>
          {e.voided && <Badge tone="bad">Voided</Badge>} {e.kind === 'reversal' && <Badge tone="warn">Reversal of #{e.reverses_entry_id}</Badge>}
          {e.memo && <p>{e.memo}</p>}
          <table className="w-full text-xs"><caption className="mb-1 text-left font-medium text-muted">Ledger postings (debit +, credit −)</caption>
            <tbody>{e.postings.map((p) => (
              <tr key={p.id} className="border-t border-border"><td className="py-1 pr-2">{p.account_name}</td><td className="num py-1 text-right">{formatMoney(p.amount, { sign: true })}</td></tr>
            ))}</tbody></table>
          {e.exchange_rate && <p className="text-xs text-muted">Exchange rate used: {e.exchange_rate}</p>}
          {e.tags.length > 0 && <div className="flex flex-wrap gap-1">{e.tags.map((t) => <Badge key={t}>{t}</Badge>)}</div>}
          <p className="text-xs text-muted">Revision {e.revision}{e.revision > 1 ? ' — earlier versions are preserved' : ''} · {e.classification}</p>
          {!e.voided && e.kind !== 'reversal' && (
            <div className="flex flex-wrap gap-2">
              <Button size="sm" onClick={() => openQuickAdd(id)}><Pencil size={14} /> Edit</Button>
              <Button size="sm" onClick={() => openQuickAdd(id, undefined, true)}><Copy size={14} /> Duplicate</Button>
              <Button size="sm" variant="danger" onClick={onVoid}><Undo2 size={14} /> Void</Button>
            </div>
          )}
        </div>
      )}
    </aside>
  )
}

function VoidDialog({ open, id, onClose, onDone }: { open: boolean; id: number | null; onClose: () => void; onDone: () => void }) {
  const qc = useQueryClient()
  const toast = useSession((s) => s.toast)
  const [reason, setReason] = useState('')
  const m = useMutation({
    mutationFn: () => api.txVoid(id as number, reason),
    onSuccess: () => { void qc.invalidateQueries(); toast('success', 'Transaction voided. A reversing entry was recorded.'); setReason(''); onClose(); onDone() },
  })
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()} title="Void transaction" description="History is never deleted: a reversing entry is posted and the original stays visible.">
      <div className="space-y-3">
        <Field label="Reason"><Input value={reason} onChange={(e) => setReason(e.target.value)} placeholder="e.g. duplicate entry" autoFocus /></Field>
        <ErrorNote error={m.error} />
        <div className="flex justify-end gap-2"><Button variant="ghost" onClick={onClose}>Cancel</Button><Button variant="danger" disabled={m.isPending} onClick={() => m.mutate()}>Void transaction</Button></div>
      </div>
    </Dialog>
  )
}
