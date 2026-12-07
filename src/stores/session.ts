import { create } from 'zustand'
import type { WorkspaceInfo } from '@/lib/types'

export type Page = 'dashboard' | 'accounts' | 'transactions' | 'reconcile' | 'budget' | 'bills' | 'goals' | 'retirement' | 'forecast' | 'reports' | 'business' | 'invoices' | 'clients' | 'bizreports' | 'networth' | 'invest' | 'debt' | 'import' | 'rules' | 'roadmap' | 'settings'
export type Toast = { id: number; kind: 'info' | 'error' | 'success'; text: string }

interface SessionState {
  workspace: WorkspaceInfo | null
  page: Page
  accountId: number | null
  search: string
  quickAdd: { open: boolean; editId: number | null; kind?: string; duplicate?: boolean }
  paletteOpen: boolean
  toasts: Toast[]
  unlock: (w: WorkspaceInfo) => void
  lock: () => void
  go: (page: Page, opts?: { accountId?: number | null; search?: string }) => void
  openQuickAdd: (editId?: number | null, kind?: string, duplicate?: boolean) => void
  closeQuickAdd: () => void
  setPalette: (open: boolean) => void
  toast: (kind: Toast['kind'], text: string) => void
  dismiss: (id: number) => void
}

let toastId = 1

export const useSession = create<SessionState>((set) => ({
  workspace: null,
  page: 'dashboard',
  accountId: null,
  search: '',
  quickAdd: { open: false, editId: null },
  paletteOpen: false,
  toasts: [],
  unlock: (workspace) => set({ workspace, page: 'dashboard', accountId: null, search: '' }),
  lock: () => set({ workspace: null, quickAdd: { open: false, editId: null }, paletteOpen: false }),
  go: (page, opts) =>
    set((s) => ({ page, accountId: opts?.accountId === undefined ? s.accountId : opts.accountId, search: opts?.search ?? '' })),
  openQuickAdd: (editId = null, kind, duplicate = false) => set({ quickAdd: { open: true, editId, kind, duplicate } }),
  closeQuickAdd: () => set({ quickAdd: { open: false, editId: null } }),
  setPalette: (paletteOpen) => set({ paletteOpen }),
  toast: (kind, text) => {
    const id = toastId++
    set((s) => ({ toasts: [...s.toasts, { id, kind, text }] }))
    setTimeout(() => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })), kind === 'error' ? 9000 : 4500)
  },
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
}))
