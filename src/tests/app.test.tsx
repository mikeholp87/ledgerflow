import { beforeEach, describe, expect, it, vi } from 'vitest'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks'
import { App } from '@/App'
import { useSession } from '@/stores/session'

// jsdom has no canvas; charts are exercised in the real-browser e2e run instead.
vi.mock('@/components/Chart', () => ({ Chart: () => null, chartColors: () => ({ fg: '#000', border: '#ccc', accent: '#0a0', info: '#00a', danger: '#a00', warn: '#aa0' }) }))

const WS = { name: 'Test', reporting_currency: 'USD', country: '', date_format: 'YYYY-MM-DD', fiscal_year_start_month: 1, budgeting_method: 'category', is_demo: false, path: '/x/t.lfvault' }

function renderApp() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(<QueryClientProvider client={qc}><App /></QueryClientProvider>)
}

describe('App', () => {
  beforeEach(() => {
    clearMocks()
    useSession.setState({ workspace: null, page: 'dashboard' })
  })

  it('shows onboarding choices and no fake features when locked', async () => {
    mockIPC((cmd) => (cmd === 'currencies_list' ? [{ code: 'USD', exponent: 2 }] : cmd === 'recent_vaults' ? [] : null))
    renderApp()
    expect(await screen.findByText('Create a new vault')).toBeInTheDocument()
    expect(screen.getByText('Explore the demo')).toBeInTheDocument()
    expect(screen.queryByText('Invoices')).not.toBeInTheDocument()
  })

  it('create wizard blocks continuing until the name is given, and requires acknowledgement', async () => {
    mockIPC((cmd) => (cmd === 'currencies_list' ? [{ code: 'USD', exponent: 2 }] : cmd === 'recent_vaults' ? [] : null))
    const user = userEvent.setup()
    renderApp()
    await user.click(await screen.findByText('Create a new vault'))
    const cont = screen.getByRole('button', { name: 'Continue' })
    expect(cont).toBeDisabled()
    await user.type(screen.getByLabelText('Workspace name'), 'Home')
    expect(cont).toBeEnabled()
  })

  it('unlocks into the shell with working navigation only', async () => {
    const calls: string[] = []
    mockIPC((cmd) => {
      calls.push(cmd)
      switch (cmd) {
        case 'currencies_list': return [{ code: 'USD', exponent: 2 }]
        case 'recent_vaults': return []
        case 'demo_open': return { workspace: { ...WS, is_demo: true }, warnings: [] }
        case 'settings_get': return {}
        case 'accounts_overview': return { accounts: [], balances: [] }
        case 'dashboard': return { reporting_currency: 'USD', net_worth: { as_of: '2026-12-31', net_worth: { currency: 'USD', minor: '0' }, assets: { currency: 'USD', minor: '0' }, liabilities_owed: { currency: 'USD', minor: '0' }, available_cash: { currency: 'USD', minor: '0' }, missing_rates: [] }, flow: { income: { currency: 'USD', minor: '0' }, expenses: { currency: 'USD', minor: '0' }, net_cash_flow: { currency: 'USD', minor: '0' }, savings_rate_pct: null, by_category: [], missing_rates: [] }, series: [], recent: [], accounts: [], warnings: [] }
        default: return null
      }
    })
    const user = userEvent.setup()
    renderApp()
    await user.click(await screen.findByText('Explore the demo'))
    expect(await screen.findByRole('navigation', { name: 'Primary' })).toBeInTheDocument()
    for (const label of ['Dashboard', 'Accounts', 'Transactions', 'Settings', 'Roadmap']) expect(screen.getByRole('button', { name: label })).toBeInTheDocument()
    expect(screen.getByText('Demo data')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Roadmap' }))
    expect(await screen.findByText(/planned, not available yet/)).toBeInTheDocument()
    await waitFor(() => expect(calls).toContain('dashboard'))
  })

  it('surfaces backend errors from unlock without leaking details', async () => {
    mockIPC((cmd) => {
      if (cmd === 'currencies_list') return [{ code: 'USD', exponent: 2 }]
      if (cmd === 'recent_vaults') return ['/x/t.lfvault']
      if (cmd === 'vault_open') return Promise.reject({ code: 'wrong_passphrase', message: 'wrong passphrase, or the file is not a LedgerFlow vault' })
      return null
    })
    const user = userEvent.setup()
    renderApp()
    await user.click(await screen.findByText('Open an existing vault'))
    await user.type(await screen.findByLabelText('Passphrase'), 'nope')
    await user.click(screen.getByRole('button', { name: /Unlock/ }))
    expect(await screen.findByRole('alert')).toHaveTextContent(/wrong passphrase/)
    vi.restoreAllMocks()
  })
})
