import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { X } from 'lucide-react'
import { api } from '@/lib/ipc'
import { setExponents } from '@/lib/money'
import { Onboarding } from '@/features/onboarding/Onboarding'
import { Shell } from '@/components/Shell'
import { useSession } from '@/stores/session'

function Toasts() {
  const { toasts, dismiss } = useSession()
  return (
    <div className="fixed bottom-10 right-4 z-[60] flex max-w-sm flex-col gap-2" aria-live="polite">
      {toasts.map((t) => (
        <div key={t.id} role={t.kind === 'error' ? 'alert' : 'status'}
          className={`flex items-start gap-2 rounded-md border px-3 py-2 text-sm shadow-lg ${t.kind === 'error' ? 'border-danger bg-dangersoft text-danger' : t.kind === 'success' ? 'border-accent bg-accentsoft text-accent' : 'border-border bg-panel'}`}>
          <span className="flex-1 break-words">{t.text}</span>
          <button aria-label="Dismiss" onClick={() => dismiss(t.id)}><X size={14} /></button>
        </div>
      ))}
    </div>
  )
}

export function App() {
  const workspace = useSession((s) => s.workspace)
  const lock = useSession((s) => s.lock)
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()

  useEffect(() => { void api.currencies().then(setExponents).catch(() => undefined) }, [])

  // Backend auto-lock notification.
  useEffect(() => {
    let un: (() => void) | undefined
    void import('@tauri-apps/api/event').then(({ listen }) => listen('vault-locked', () => { lock(); qc.clear(); toast('info', 'Vault locked after inactivity.') })).then((u) => { un = u }).catch(() => undefined)
    return () => un?.()
  }, [lock, qc, toast])

  // Report user activity (throttled) so the backend inactivity timer resets.
  useEffect(() => {
    if (!workspace) return
    let last = 0
    const ping = () => { const n = Date.now(); if (n - last > 20_000) { last = n; void api.touch().catch(() => undefined) } }
    for (const ev of ['keydown', 'mousedown', 'wheel']) window.addEventListener(ev, ping, { passive: true })
    return () => { for (const ev of ['keydown', 'mousedown', 'wheel']) window.removeEventListener(ev, ping) }
  }, [workspace])

  return (
    <>
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:left-2 focus:top-2 focus:z-50 focus:rounded focus:bg-panel focus:p-2">Skip to content</a>
      {workspace ? <Shell /> : <Onboarding />}
      <Toasts />
    </>
  )
}
