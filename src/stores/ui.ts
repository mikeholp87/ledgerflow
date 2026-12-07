import { create } from 'zustand'
import { rangeFor, type DateRange } from '@/lib/dates'

export type Theme = 'system' | 'light' | 'dark'
export type Density = 'comfortable' | 'compact'

interface UiState {
  theme: Theme
  density: Density
  fontScale: number
  reduceMotion: boolean
  sidebarCollapsed: boolean
  range: DateRange
  set: (patch: Partial<Omit<UiState, 'set'>>) => void
}

const KEY = 'ledgerflow.ui.v1'
type Persisted = Pick<UiState, 'theme' | 'density' | 'fontScale' | 'reduceMotion' | 'sidebarCollapsed'>
const defaults: Persisted = { theme: 'system', density: 'comfortable', fontScale: 1, reduceMotion: false, sidebarCollapsed: false }

function load(): Persisted {
  try {
    return { ...defaults, ...(JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Persisted>) }
  } catch {
    return defaults
  }
}

export const useUi = create<UiState>((set, get) => ({
  ...load(),
  range: rangeFor('this_month'),
  set: (patch) => {
    set(patch)
    const { theme, density, fontScale, reduceMotion, sidebarCollapsed } = get()
    try {
      localStorage.setItem(KEY, JSON.stringify({ theme, density, fontScale, reduceMotion, sidebarCollapsed }))
    } catch { /* storage unavailable: preferences just won't persist */ }
    applyUi()
  },
}))

export function applyUi() {
  const { theme, density, fontScale, reduceMotion } = useUi.getState()
  const dark = theme === 'dark' || (theme === 'system' && window.matchMedia?.('(prefers-color-scheme: dark)').matches)
  const root = document.documentElement
  root.classList.toggle('dark', dark)
  root.dataset.density = density
  root.dataset.motion = reduceMotion ? 'reduce' : 'full'
  root.style.setProperty('--font-scale', String(fontScale))
}
