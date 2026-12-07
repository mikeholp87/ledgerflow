import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { exponentOf, formatMoney, mulDecimalToMinor, parseAmount } from '@/lib/money'
import { today } from '@/lib/dates'
import type { Position, SecurityKind, Security } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { useSession } from '@/stores/session'

const NUM_RE = /^\d+(\.\d{1,8})?$/
const KINDS: SecurityKind[] = ['stock', 'etf', 'fund', 'bond', 'crypto', 'other']
const STALE_DAYS = 7
const daysAgo = (iso: string) => Math.floor((Date.now() - new Date(`${iso}T00:00:00`).getTime()) / 86_400_000)

function refreshAll(qc: ReturnType<typeof useQueryClient>) {
  for (const k of ['portfolio', 'invest-trades', 'nw-history', 'assets', 'dashboard', 'accounts', 'prices', 'securities']) void qc.invalidateQueries({ queryKey: [k] })
}

export function Investments() {
  const [tab, setTab] = useState<'portfolio' | 'trades' | 'securities'>('portfolio')
  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Investments</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        Track holdings, cost basis and gains from your own trades and prices. Prices are entered by you; nothing is fetched online. Market value changes move your net worth but are not counted as income.
        Stock splits, short sales and options are not supported yet.
      </p>
      <div role="tablist" aria-label="Investment views" className="mb-4 flex gap-1 border-b border-border">
        {([['portfolio', 'Portfolio'], ['trades', 'Trades'], ['securities', 'Securities and prices']] as const).map(([id, label]) => (
          <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}
            className={`-mb-px border-b-2 px-3 py-2 text-sm ${tab === id ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-fg'}`}>{label}</button>
        ))}
      </div>
      {tab === 'portfolio' && <PortfolioTab />}
      {tab === 'trades' && <TradesTab />}
      {tab === 'securities' && <SecuritiesTab />}
    </div>
  )
}

// ------------------------------------------------------------------ portfolio

function PortfolioTab() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const pf = useQuery({ queryKey: ['portfolio'], queryFn: () => api.portfolio(today()) })
  const [trade, setTrade] = useState<{ kind: 'buy' | 'sell'; position: Position | null } | null>(null)
  const mark = useMutation({
    mutationFn: () => api.investMark(today()),
    onSuccess: (r) => { toast('success', r.length ? `Updated ${r.length} holding${r.length === 1 ? '' : 's'} to the latest prices` : 'Everything is already at the latest prices'); refreshAll(qc) },
    onError: (e: Error) => toast('error', e.message),
  })
  if (pf.isLoading) return <Spinner />
  const p = pf.data
  const stale = p?.positions.some((x) => x.needs_refresh && !x.closed)
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-2">
        <Button variant="primary" onClick={() => setTrade({ kind: 'buy', position: null })}>Record a buy</Button>
        <Button onClick={() => setTrade({ kind: 'sell', position: null })}>Record a sale</Button>
        <Button disabled={mark.isPending} onClick={() => mark.mutate()}>Update values to latest prices</Button>
      </div>
      {stale && <p role="note" className="text-sm text-warn">Some holdings are carried in your books at an older value than their latest price. Update values to bring net worth up to date.</p>}
      {p && p.totals.length > 0 && (
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {p.totals.map((t) => (
            <Card key={t.currency} className="col-span-full grid gap-3 p-3 sm:grid-cols-2 lg:grid-cols-4" role="group" aria-label={`Totals in ${t.currency}`}>
              <Stat label={`Market value (${t.currency})`} v={formatMoney(t.market_value)} sub={t.unpriced > 0 ? `${t.unpriced} holding${t.unpriced === 1 ? '' : 's'} without a price left out` : undefined} />
              <Stat label="Cost basis" v={formatMoney(t.cost_basis)} />
              <Stat label="Unrealized gain" v={formatMoney(t.unrealized, { sign: true })} bad={t.unrealized.minor.startsWith('-')} />
              <Stat label="Realized gain (all time)" v={formatMoney(t.realized, { sign: true })} bad={t.realized.minor.startsWith('-')} />
            </Card>
          ))}
        </div>
      )}
      <Card className="overflow-x-auto p-4">
        <h2 className="mb-2 font-medium">Holdings</h2>
        {(p?.positions ?? []).length === 0 ? <p className="text-sm text-muted">No holdings yet. Add a security under Securities and prices, then record a buy.</p> : (
          <table aria-label="Holdings" className="w-full min-w-[56rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Security</th><th>Account</th><th className="text-right">Quantity</th><th className="text-right">Cost basis</th><th className="text-right">Price</th><th className="text-right">Market value</th><th className="text-right">Gain</th><th><span className="sr-only">Actions</span></th></tr></thead>
            <tbody>{p?.positions.map((x) => (
              <tr key={x.holding_id} className={`border-b border-border ${x.closed ? 'text-muted' : ''}`}>
                <td className="p-1"><b>{x.symbol}</b> <span className="text-muted">{x.name}</span> {x.closed && <Badge tone="neutral">closed</Badge>}</td>
                <td>{x.brokerage_name}</td>
                <td className="num text-right">{x.quantity}</td>
                <td className="num text-right">{formatMoney(x.cost_basis)}</td>
                <td className="num text-right">{x.price ?? '—'}{x.price_date && daysAgo(x.price_date) > STALE_DAYS && !x.closed && <div className="text-xs text-warn">as of {x.price_date}</div>}</td>
                <td className="num text-right">{x.market_value ? formatMoney(x.market_value) : <Badge tone="warn">no price</Badge>}</td>
                <td className={`num text-right ${x.unrealized?.minor.startsWith('-') ? 'text-danger' : ''}`}>{x.unrealized ? formatMoney(x.unrealized, { sign: true }) : '—'}{x.unrealized_pct && <div className="text-xs text-muted">{x.unrealized_pct}%</div>}</td>
                <td className="p-1 text-right whitespace-nowrap">{!x.closed && <><Button size="sm" onClick={() => setTrade({ kind: 'buy', position: x })}>Buy</Button> <Button size="sm" onClick={() => setTrade({ kind: 'sell', position: x })}>Sell</Button></>}</td>
              </tr>))}</tbody>
          </table>
        )}
      </Card>
      {p && p.allocation.length > 0 && (
        <Card className="p-4"><h2 className="mb-2 font-medium">Allocation by kind</h2>
          <table aria-label="Allocation" className="w-full max-w-md text-sm"><thead><tr className="text-left text-xs text-muted"><th className="py-1">Kind</th><th className="text-right">Value</th><th className="text-right">Share</th></tr></thead>
            <tbody>{p.allocation.map((a) => <tr key={`${a.kind}-${a.currency}`} className="border-t border-border"><td className="py-1">{a.kind}</td><td className="num text-right">{formatMoney(a.value)}</td><td className="num text-right">{a.pct}%</td></tr>)}</tbody></table></Card>
      )}
      {p && p.realized_by_year.length > 0 && (
        <Card className="p-4"><h2 className="mb-2 font-medium">Realized gains by year</h2>
          <table aria-label="Realized gains by year" className="w-full max-w-md text-sm"><thead><tr className="text-left text-xs text-muted"><th className="py-1">Year</th><th className="text-right">Gain after fees</th></tr></thead>
            <tbody>{p.realized_by_year.map((y) => <tr key={y.year + y.realized.currency} className="border-t border-border"><td className="py-1">{y.year}</td><td className="num text-right">{formatMoney(y.realized, { sign: true })}</td></tr>)}</tbody></table>
          <p className="mt-2 text-xs text-muted">First-in-first-out lots, net of trading fees. A reference figure, not tax advice.</p></Card>
      )}
      {trade && <TradeDialog kind={trade.kind} position={trade.position} onClose={() => setTrade(null)} />}
    </div>
  )
}

function Stat({ label, v, sub, bad }: { label: string; v: string; sub?: string; bad?: boolean }) {
  return <div><div className="text-xs text-muted">{label}</div><div className={`num text-lg font-semibold ${bad ? 'text-danger' : ''}`}>{v}</div>{sub && <div className="text-xs text-muted">{sub}</div>}</div>
}

function TradeDialog({ kind, position, onClose }: { kind: 'buy' | 'sell'; position: Position | null; onClose: () => void }) {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const secs = useQuery({ queryKey: ['securities'], queryFn: api.securities })
  const overview = useQuery({ queryKey: ['accounts', false], queryFn: () => api.accountsOverview(false) })
  const pf = useQuery({ queryKey: ['portfolio'], queryFn: () => api.portfolio(today()) })
  const [secId, setSecId] = useState<number | null>(position?.security_id ?? null)
  const holdingAccounts = new Set((pf.data?.positions ?? []).map((x) => x.holding_account_id))
  const accounts = (overview.data?.accounts ?? []).filter((a) => a.kind === 'asset' && !a.is_archived && !holdingAccounts.has(a.id))
  const [acctId, setAcctId] = useState<number | null>(position?.brokerage_account_id ?? null)
  const [date, setDate] = useState(today())
  const [qty, setQty] = useState('')
  const [price, setPrice] = useState(position?.price ?? '')
  const [fee, setFee] = useState('')
  const sec: Security | undefined = secs.data?.find((s) => s.id === (secId ?? secs.data?.[0]?.id))
  const account = accounts.find((a) => a.id === (acctId ?? accounts.find((x) => x.currency === sec?.currency)?.id))
  const cur = sec?.currency ?? 'USD'
  const feeM = fee.trim() ? parseAmount(fee, cur) : { currency: cur, minor: '0' }
  const held = pf.data?.positions.find((x) => x.security_id === sec?.id && x.brokerage_account_id === account?.id)
  const problem = !sec ? 'Add a security first (Securities and prices).' : !account ? `Choose an account in ${cur}.` : account.currency !== sec.currency ? `${sec.symbol} trades in ${sec.currency}; choose an account in ${sec.currency}.` : !NUM_RE.test(qty) || Number(qty) <= 0 ? 'Quantity must be a positive number with at most 8 decimals.' : !NUM_RE.test(price) || Number(price) <= 0 ? 'Price must be a positive number with at most 8 decimals.' : !feeM || feeM.minor.startsWith('-') ? 'Fee must be an amount like 4.95.' : null
  const save = useMutation({
    mutationFn: () => {
      const request = { brokerage_account_id: (account as NonNullable<typeof account>).id, security_id: (sec as Security).id, date, quantity: qty, price, fee: feeM, note: '' }
      return kind === 'buy' ? api.investBuy(request) : api.investSell(request)
    },
    onSuccess: (r) => { toast('success', kind === 'buy' ? `Bought ${qty} ${sec?.symbol}` : `Sold ${qty} ${sec?.symbol}; realized ${r.realized_gain ? formatMoney(r.realized_gain, { sign: true }) : '—'} after fees`); refreshAll(qc); onClose() },
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} title={kind === 'buy' ? 'Record a buy' : 'Record a sale'} description={kind === 'buy' ? 'The fee is added to the cost basis. Cash leaves the account you choose.' : 'Shares are sold first-in-first-out. Net proceeds go to the account you choose.'}>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Security" className="sm:col-span-2"><Select value={sec?.id ?? ''} onChange={(e) => setSecId(Number(e.target.value))}>{(secs.data ?? []).map((s) => <option key={s.id} value={s.id}>{s.symbol} {s.name && `— ${s.name}`} ({s.currency})</option>)}</Select></Field>
        <Field label={kind === 'buy' ? 'Pay from account' : 'Proceeds go to account'} className="sm:col-span-2"><Select value={account?.id ?? ''} onChange={(e) => setAcctId(Number(e.target.value))}>{accounts.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.currency})</option>)}</Select></Field>
        <Field label="Date"><Input type="date" value={date} onChange={(e) => setDate(e.target.value)} /></Field>
        <Field label="Quantity" hint={kind === 'sell' && held ? `You hold ${held.quantity}` : undefined}><Input inputMode="decimal" value={qty} onChange={(e) => setQty(e.target.value)} /></Field>
        <Field label="Price per unit"><Input inputMode="decimal" value={price} onChange={(e) => setPrice(e.target.value)} /></Field>
        <Field label="Fee (optional)"><Input inputMode="decimal" placeholder="0.00" value={fee} onChange={(e) => setFee(e.target.value)} /></Field>
      </div>
      {problem ? <p className="mt-2 text-xs text-muted">{problem}</p> : <p className="mt-2 text-sm" role="status">{`${formatMoney({ currency: cur, minor: String(mulDecimalToMinor(qty, price, exponentOf(cur)) ?? 0n) })} before fees (the exact amount is calculated when you save).`}</p>}
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!!problem || save.isPending} onClick={() => save.mutate()}>{kind === 'buy' ? 'Record buy' : 'Record sale'}</Button></div>
    </Dialog>
  )
}

// ------------------------------------------------------------------ trades

function TradesTab() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const trades = useQuery({ queryKey: ['invest-trades'], queryFn: () => api.investTrades(null) })
  const [target, setTarget] = useState<number | null>(null)
  const [reason, setReason] = useState('')
  const del = useMutation({
    mutationFn: () => api.investVoid(target as number, reason),
    onSuccess: () => { toast('success', 'Trade voided; its transaction was reversed'); setTarget(null); setReason(''); refreshAll(qc) },
  })
  const latest = useMemo(() => {
    const seen = new Set<number>(); const ids = new Set<number>()
    for (const t of trades.data ?? []) { if (!t.voided && !seen.has(t.holding_id)) { seen.add(t.holding_id); ids.add(t.id) } }
    return ids
  }, [trades.data])
  if (trades.isLoading) return <Spinner />
  const rows = trades.data ?? []
  if (rows.length === 0) return <p className="text-sm text-muted">No trades recorded yet.</p>
  return (
    <>
      <Card className="overflow-x-auto p-4">
        <table aria-label="Trades" className="w-full min-w-[48rem] text-sm">
          <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-1">Date</th><th>Trade</th><th className="text-right">Quantity</th><th className="text-right">Price</th><th className="text-right">Fee</th><th className="text-right">Gain after fees</th><th><span className="sr-only">Actions</span></th></tr></thead>
          <tbody>{rows.map((t) => (
            <tr key={t.id} className={`border-b border-border ${t.voided ? 'text-muted' : ''}`}>
              <td className="p-1">{t.date}</td><td>{t.kind === 'buy' ? 'Buy' : 'Sell'} {t.symbol} <span className="text-muted">({t.brokerage_name})</span> {t.voided && <Badge tone="neutral">voided</Badge>}</td>
              <td className="num text-right">{t.quantity}</td><td className="num text-right">{t.price}</td><td className="num text-right">{formatMoney(t.fee)}</td>
              <td className="num text-right">{t.realized_gain ? formatMoney(t.realized_gain, { sign: true }) : ''}</td>
              <td className="p-1 text-right">{latest.has(t.id) && <Button size="sm" variant="ghost" onClick={() => setTarget(t.id)}>Void</Button>}</td>
            </tr>))}</tbody>
        </table>
        <p className="mt-2 text-xs text-muted">Only the most recent trade of each holding can be voided.</p>
      </Card>
      <Dialog open={target !== null} onOpenChange={(o) => { if (!o) setTarget(null) }} title="Void this trade" description="The trade’s transaction is reversed (history is kept) and its lots are restored.">
        <Field label="Reason (recorded in the audit log)"><Input value={reason} onChange={(e) => setReason(e.target.value)} /></Field>
        <ErrorNote error={del.error} />
        <div className="mt-4 flex justify-end gap-2"><Button onClick={() => setTarget(null)}>Cancel</Button><Button variant="danger" disabled={!reason.trim() || del.isPending} onClick={() => del.mutate()}>Void trade</Button></div>
      </Dialog>
    </>
  )
}

// ------------------------------------------------------------------ securities and prices

function SecuritiesTab() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const workspace = useSession((s) => s.workspace)
  const secs = useQuery({ queryKey: ['securities'], queryFn: api.securities })
  const [f, setF] = useState({ symbol: '', name: '', kind: 'stock' as SecurityKind, currency: workspace?.reporting_currency ?? 'USD' })
  const [selId, setSelId] = useState<number | null>(null)
  const sel = secs.data?.find((s) => s.id === (selId ?? secs.data?.[0]?.id))
  const prices = useQuery({ queryKey: ['prices', sel?.id], queryFn: () => api.prices((sel as Security).id), enabled: !!sel })
  const [pd, setPd] = useState(today())
  const [pp, setPp] = useState('')
  const add = useMutation({
    mutationFn: () => api.securityCreate(f.symbol, f.name, f.currency, f.kind),
    onSuccess: () => { toast('success', `Added ${f.symbol.toUpperCase()}`); setF({ ...f, symbol: '', name: '' }); refreshAll(qc) },
    onError: (e: Error) => toast('error', e.message),
  })
  const setPrice = useMutation({
    mutationFn: () => api.priceSet((sel as Security).id, pd, pp),
    onSuccess: () => { toast('success', `Saved ${sel?.symbol} price`); setPp(''); refreshAll(qc) },
    onError: (e: Error) => toast('error', e.message),
  })
  const priceOk = NUM_RE.test(pp) && Number(pp) > 0
  return (
    <div className="grid gap-4 lg:grid-cols-2">
      <Card className="p-4">
        <h2 className="mb-2 font-medium">Add a security</h2>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Symbol"><Input value={f.symbol} onChange={(e) => setF({ ...f, symbol: e.target.value })} /></Field>
          <Field label="Name (optional)"><Input value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} /></Field>
          <Field label="Kind"><Select value={f.kind} onChange={(e) => setF({ ...f, kind: e.target.value as SecurityKind })}>{KINDS.map((k) => <option key={k} value={k}>{k}</option>)}</Select></Field>
          <Field label="Currency"><Input value={f.currency} maxLength={3} onChange={(e) => setF({ ...f, currency: e.target.value.toUpperCase() })} /></Field>
        </div>
        <Button className="mt-3" variant="primary" disabled={!f.symbol.trim() || f.currency.length !== 3 || add.isPending} onClick={() => add.mutate()}>Add security</Button>
        <ul aria-label="Securities" className="mt-4 text-sm">{(secs.data ?? []).map((s) => <li key={s.id} className="border-t border-border py-1"><b>{s.symbol}</b> {s.name} <Badge tone="neutral">{s.kind}</Badge> <span className="text-muted">{s.currency}</span></li>)}</ul>
      </Card>
      <Card className="p-4">
        <h2 className="mb-2 font-medium">Record a price</h2>
        {!sel ? <p className="text-sm text-muted">Add a security first.</p> : (
          <>
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label="Security"><Select value={sel.id} onChange={(e) => setSelId(Number(e.target.value))}>{(secs.data ?? []).map((s) => <option key={s.id} value={s.id}>{s.symbol}</option>)}</Select></Field>
              <Field label="Date"><Input type="date" value={pd} onChange={(e) => setPd(e.target.value)} /></Field>
              <Field label={`Price (${sel.currency})`} error={pp && !priceOk ? 'A positive number, up to 8 decimals.' : null}><Input inputMode="decimal" value={pp} onChange={(e) => setPp(e.target.value)} /></Field>
            </div>
            <Button className="mt-3" disabled={!priceOk || setPrice.isPending} onClick={() => setPrice.mutate()}>Save price</Button>
            <table aria-label="Recent prices" className="mt-4 w-full text-sm"><thead><tr className="text-left text-xs text-muted"><th className="py-1">Date</th><th className="text-right">Price</th></tr></thead>
              <tbody>{(prices.data ?? []).slice(0, 12).map((p) => <tr key={p.date} className="border-t border-border"><td className="py-1">{p.date}</td><td className="num text-right">{p.price}</td></tr>)}</tbody></table>
          </>
        )}
      </Card>
    </div>
  )
}
