import { useMemo, useState } from 'react'
import { api } from '@/lib/ipc'
import { Dialog, Input } from '@/components/ui'
import { useSession } from '@/stores/session'
import { useUi } from '@/stores/ui'
import { useQueryClient } from '@tanstack/react-query'

interface Cmd { id: string; label: string; run: () => void }

export function CommandPalette() {
  const { paletteOpen, setPalette, go, openQuickAdd, lock, toast } = useSession()
  const ui = useUi()
  const qc = useQueryClient()
  const [q, setQ] = useState('')
  const [i, setI] = useState(0)
  const cmds: Cmd[] = useMemo(() => [
    { id: 'new', label: 'New transaction', run: () => openQuickAdd() },
    { id: 'dash', label: 'Go to Dashboard', run: () => go('dashboard') },
    { id: 'acc', label: 'Go to Accounts', run: () => go('accounts') },
    { id: 'tx', label: 'Go to Transactions', run: () => go('transactions') },
    { id: 'bud', label: 'Go to Budget Planner', run: () => go('budget') },
    { id: 'bills', label: 'Go to Bills and Income', run: () => go('bills') },
    { id: 'goals', label: 'Go to Savings Goals', run: () => go('goals') },
    { id: 'rec', label: 'Go to Reconciliation', run: () => go('reconcile') },
    { id: 'rep', label: 'Go to Reports', run: () => go('reports') },
    { id: 'biz', label: 'Go to Business Overview', run: () => go('business') },
    { id: 'inv2', label: 'Go to Invoices', run: () => go('invoices') },
    { id: 'cli', label: 'Go to Clients', run: () => go('clients') },
    { id: 'bzr', label: 'Go to Business Reports', run: () => go('bizreports') },
    { id: 'ret', label: 'Go to Retirement', run: () => go('retirement') },
    { id: 'fc', label: 'Go to Cash Flow Forecast', run: () => go('forecast') },
    { id: 'inv', label: 'Go to Investments', run: () => go('invest') },
    { id: 'nw', label: 'Go to Net Worth and Assets', run: () => go('networth') },
    { id: 'debt', label: 'Go to Debt and Loans', run: () => go('debt') },
    { id: 'imp', label: 'Import statements', run: () => go('import') },
    { id: 'rul', label: 'Go to Rules', run: () => go('rules') },
    { id: 'set', label: 'Go to Settings', run: () => go('settings') },
    { id: 'road', label: 'View roadmap', run: () => go('roadmap') },
    { id: 'bk', label: 'Create backup now', run: () => { api.backupCreate(null).then((r) => toast('success', `Backup verified: ${r.path}`)).catch((e: Error) => toast('error', e.message)) } },
    { id: 'theme', label: `Switch to ${ui.theme === 'dark' ? 'light' : 'dark'} theme`, run: () => ui.set({ theme: ui.theme === 'dark' ? 'light' : 'dark' }) },
    { id: 'lock', label: 'Lock vault', run: () => { void api.vaultLock().then(() => { lock(); qc.clear() }) } },
  ], [go, openQuickAdd, lock, toast, ui, qc])
  const shown = cmds.filter((c) => c.label.toLowerCase().includes(q.toLowerCase()))
  const run = (c?: Cmd) => { if (!c) return; setPalette(false); setQ(''); setI(0); c.run() }
  return (
    <Dialog open={paletteOpen} onOpenChange={(o) => { setPalette(o); if (!o) { setQ(''); setI(0) } }} title="Command palette" description="Type to filter, arrow keys to choose, Enter to run.">
      <Input autoFocus placeholder="Type a command…" value={q} aria-label="Command"
        onChange={(e) => { setQ(e.target.value); setI(0) }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') { e.preventDefault(); setI((x) => Math.min(shown.length - 1, x + 1)) }
          else if (e.key === 'ArrowUp') { e.preventDefault(); setI((x) => Math.max(0, x - 1)) }
          else if (e.key === 'Enter') { e.preventDefault(); run(shown[i]) }
        }} />
      <ul role="listbox" aria-label="Commands" className="mt-3 max-h-72 overflow-y-auto">
        {shown.map((c, idx) => (
          <li key={c.id} role="option" aria-selected={idx === i}>
            <button type="button" onClick={() => run(c)} className={`w-full rounded px-3 py-2 text-left text-sm ${idx === i ? 'bg-accentsoft text-accent' : 'hover:bg-panel2'}`}>{c.label}</button>
          </li>
        ))}
        {shown.length === 0 && <li className="px-3 py-2 text-sm text-muted">No matching commands.</li>}
      </ul>
    </Dialog>
  )
}
