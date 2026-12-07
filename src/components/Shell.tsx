import { useEffect, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { BarChart3, BookOpen, CalendarClock, ChevronLeft, ChevronRight, Command, LayoutDashboard, Lock, Map as MapIcon, PiggyBank, Plus, Scale, Search, Settings as Cog, Wallet, ListOrdered, ShieldCheck, DatabaseBackup, Target, FileUp, Wand2, Landmark, TrendingUp, LineChart, Briefcase, Hourglass, Building2, FileText, Users, ClipboardList } from 'lucide-react'
import { api } from '@/lib/ipc'
import { RANGE_LABELS, rangeFor, type RangeKey, isValidIsoDate } from '@/lib/dates'
import { Badge, Button, Input, Select } from '@/components/ui'
import { useSession, type Page } from '@/stores/session'
import { useUi } from '@/stores/ui'
import { Dashboard } from '@/features/dashboard/Dashboard'
import { Accounts } from '@/features/accounts/Accounts'
import { Transactions } from '@/features/transactions/Transactions'
import { TransactionDialog } from '@/features/transactions/TransactionDialog'
import { Settings } from '@/features/settings/Settings'
import { Roadmap } from '@/features/roadmap/Roadmap'
import { Budget } from '@/features/budget/Budget'
import { Bills } from '@/features/bills/Bills'
import { Goals } from '@/features/goals/Goals'
import { Reconcile } from '@/features/reconcile/Reconcile'
import { Reports } from '@/features/reports/Reports'
import { Debt } from '@/features/debt/Debt'
import { Forecast } from '@/features/forecast/Forecast'
import { Retirement } from '@/features/retirement/Retirement'
import { BusinessHome } from '@/features/business/BusinessHome'
import { Invoices } from '@/features/business/Invoices'
import { Clients } from '@/features/business/Clients'
import { BusinessReports } from '@/features/business/BusinessReports'
import { NetWorth } from '@/features/networth/NetWorth'
import { Investments } from '@/features/investments/Investments'
import { Import } from '@/features/imports/Import'
import { Rules } from '@/features/rules/Rules'
import { CommandPalette } from './CommandPalette'

const NAV: { group: string; items: { id: Page; label: string; icon: React.ReactNode }[] }[] = [
  { group: 'Overview', items: [
    { id: 'dashboard', label: 'Dashboard', icon: <LayoutDashboard size={18} /> },
    { id: 'accounts', label: 'Accounts', icon: <Wallet size={18} /> },
    { id: 'transactions', label: 'Transactions', icon: <ListOrdered size={18} /> },
    { id: 'reconcile', label: 'Reconciliation', icon: <Scale size={18} /> },
  ] },
  { group: 'Planning', items: [
    { id: 'budget', label: 'Budget Planner', icon: <PiggyBank size={18} /> },
    { id: 'bills', label: 'Bills and Income', icon: <CalendarClock size={18} /> },
    { id: 'goals', label: 'Savings Goals', icon: <Target size={18} /> },
    { id: 'forecast', label: 'Cash Flow Forecast', icon: <LineChart size={18} /> },
    { id: 'retirement', label: 'Retirement', icon: <Hourglass size={18} /> },
    { id: 'debt', label: 'Debt and Loans', icon: <Landmark size={18} /> },
  ] },
  { group: 'Analytics', items: [
    { id: 'reports', label: 'Reports', icon: <BarChart3 size={18} /> },
    { id: 'networth', label: 'Net Worth and Assets', icon: <TrendingUp size={18} /> },
    { id: 'invest', label: 'Investments', icon: <Briefcase size={18} /> },
  ] },
  { group: 'Business', items: [
    { id: 'business', label: 'Business Overview', icon: <Building2 size={18} /> },
    { id: 'invoices', label: 'Invoices', icon: <FileText size={18} /> },
    { id: 'clients', label: 'Clients', icon: <Users size={18} /> },
    { id: 'bizreports', label: 'Business Reports', icon: <ClipboardList size={18} /> },
  ] },
  { group: 'Automation', items: [
    { id: 'import', label: 'Import statements', icon: <FileUp size={18} /> },
    { id: 'rules', label: 'Rules', icon: <Wand2 size={18} /> },
  ] },
  { group: 'Tools', items: [
    { id: 'settings', label: 'Settings', icon: <Cog size={18} /> },
    { id: 'roadmap', label: 'Roadmap', icon: <MapIcon size={18} /> },
  ] },
]

export function Shell() {
  const { page, go, workspace, lock, openQuickAdd, setPalette } = useSession()
  const { sidebarCollapsed, range, set } = useUi()
  const qc = useQueryClient()
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settingsGet })
  const [globalSearch, setGlobalSearch] = useState('')

  // Shortcuts: avoid hijacking text editing (Ctrl+Z/Shift+Z are left to inputs; no app-level undo yet).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey
      if (!mod) return
      const k = e.key.toLowerCase()
      if (k === 'n' && !e.shiftKey) { e.preventDefault(); openQuickAdd() }
      else if (k === 'k') { e.preventDefault(); setPalette(true) }
      else if (k === 'f' && !e.shiftKey) { e.preventDefault(); go('transactions'); setTimeout(() => document.getElementById('tx-search')?.focus(), 50) }
      else if (k === 's' && e.shiftKey) { e.preventDefault(); void api.backupCreate(null).then((r) => useSession.getState().toast('success', `Backup verified: ${r.path}`)).catch((er: Error) => useSession.getState().toast('error', er.message)) }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [openQuickAdd, setPalette, go])

  const lockNow = async () => { await api.vaultLock(); lock(); qc.clear() }

  return (
    <div className="flex h-full flex-col">
      <div className="flex min-h-0 flex-1">
        <nav aria-label="Primary" className={`flex shrink-0 flex-col border-r border-border bg-panel transition-[width] ${sidebarCollapsed ? 'w-14' : 'w-56'}`}>
          <div className="flex h-14 items-center gap-2 px-3">
            <BookOpen className="shrink-0 text-accent" size={22} />
            {!sidebarCollapsed && <span className="font-semibold">LedgerFlow</span>}
          </div>
          <div className="flex-1 overflow-y-auto px-2 pb-2">
            {NAV.map((g) => (
              <div key={g.group} className="mb-3">
                {!sidebarCollapsed && <div className="px-2 pb-1 text-[11px] font-semibold uppercase tracking-wide text-muted">{g.group}</div>}
                {g.items.map((it) => (
                  <button key={it.id} type="button" onClick={() => go(it.id)} aria-current={page === it.id ? 'page' : undefined} title={it.label}
                    className={`mb-0.5 flex w-full items-center gap-3 rounded-md px-2.5 py-2 text-sm ${page === it.id ? 'bg-accentsoft text-accent' : 'text-fg hover:bg-panel2'}`}>
                    {it.icon}{!sidebarCollapsed && it.label}
                  </button>
                ))}
              </div>
            ))}
          </div>
          <button type="button" aria-label={sidebarCollapsed ? 'Expand sidebar' : 'Collapse sidebar'} onClick={() => set({ sidebarCollapsed: !sidebarCollapsed })} className="flex h-10 items-center justify-center border-t border-border text-muted hover:text-fg">
            {sidebarCollapsed ? <ChevronRight size={16} /> : <ChevronLeft size={16} />}
          </button>
        </nav>
        <div className="flex min-w-0 flex-1 flex-col">
          <header className="flex h-14 shrink-0 items-center gap-3 border-b border-border bg-panel px-4">
            <form className="relative w-72" role="search" onSubmit={(e) => { e.preventDefault(); go('transactions', { search: globalSearch }) }}>
              <Search size={14} className="absolute left-2.5 top-3 text-muted" />
              <Input aria-label="Search transactions" className="pl-8" placeholder="Search transactions (Ctrl+F)" value={globalSearch} onChange={(e) => setGlobalSearch(e.target.value)} />
            </form>
            <Button variant="primary" onClick={() => openQuickAdd()}><Plus size={16} /> New transaction</Button>
            <div className="flex-1" />
            <RangePicker value={range.key} from={range.from} to={range.to} onChange={(r) => set({ range: r })} />
            <Button variant="ghost" size="icon" aria-label="Command palette (Ctrl+K)" onClick={() => setPalette(true)}><Command size={16} /></Button>
            <span className="max-w-48 truncate text-sm text-muted" title={workspace?.name}>{workspace?.name}</span>
            {workspace?.is_demo && <Badge tone="warn">Demo data</Badge>}
            <Button variant="ghost" size="icon" aria-label="Lock vault" onClick={lockNow}><Lock size={16} /></Button>
          </header>
          <main className="min-h-0 flex-1 overflow-hidden" id="main">
            {page === 'dashboard' && <Dashboard />}
            {page === 'accounts' && <Accounts />}
            {page === 'transactions' && <Transactions />}
            {page === 'reconcile' && <Reconcile />}
            {page === 'budget' && <Budget />}
            {page === 'bills' && <Bills />}
            {page === 'goals' && <Goals />}
            {page === 'reports' && <Reports />}
            {page === 'forecast' && <Forecast />}
            {page === 'retirement' && <Retirement />}
            {page === 'business' && <BusinessHome />}
            {page === 'invoices' && <Invoices />}
            {page === 'clients' && <Clients />}
            {page === 'bizreports' && <BusinessReports />}
            {page === 'debt' && <Debt />}
            {page === 'networth' && <NetWorth />}
            {page === 'invest' && <Investments />}
            {page === 'import' && <Import />}
            {page === 'rules' && <Rules />}
            {page === 'settings' && <Settings />}
            {page === 'roadmap' && <Roadmap />}
          </main>
        </div>
      </div>
      <footer className="flex h-7 shrink-0 items-center gap-4 border-t border-border bg-panel px-3 text-xs text-muted">
        <span className="flex items-center gap-1"><ShieldCheck size={13} className="text-accent" /> Encrypted vault · unlocked</span>
        <span className="flex items-center gap-1"><DatabaseBackup size={13} /> Last backup: {settings.data?.last_backup_at ? new Date(settings.data.last_backup_at).toLocaleString() : workspace?.is_demo ? 'not applicable (demo)' : 'none yet'}</span>
        <span className="truncate" title={workspace?.path}>{workspace?.path}</span>
        <span className="ml-auto">Reporting currency: {workspace?.reporting_currency}</span>
      </footer>
      <TransactionDialog />
      <CommandPalette />
    </div>
  )
}

function RangePicker({ value, from, to, onChange }: { value: RangeKey; from: string; to: string; onChange: (r: { key: RangeKey; from: string; to: string }) => void }) {
  return (
    <div className="flex items-center gap-2">
      <Select aria-label="Date range" className="w-40" value={value} onChange={(e) => { const k = e.target.value as RangeKey; onChange(k === 'custom' ? { key: k, from, to } : rangeFor(k)) }}>
        {(Object.keys(RANGE_LABELS) as RangeKey[]).map((k) => <option key={k} value={k}>{RANGE_LABELS[k]}</option>)}
      </Select>
      {value === 'custom' && <>
        <Input aria-label="From date" type="date" className="w-36" value={from} onChange={(e) => isValidIsoDate(e.target.value) && onChange({ key: 'custom', from: e.target.value, to })} />
        <Input aria-label="To date" type="date" className="w-36" value={to} onChange={(e) => isValidIsoDate(e.target.value) && onChange({ key: 'custom', from, to: e.target.value })} />
      </>}
    </div>
  )
}
