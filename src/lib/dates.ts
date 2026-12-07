const pad = (n: number) => String(n).padStart(2, '0')
export const isoDate = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
export const today = () => isoDate(new Date())

export type RangeKey = 'this_month' | 'last_month' | 'last_3' | 'ytd' | 'last_12' | 'custom'
export interface DateRange { key: RangeKey; from: string; to: string }

export function rangeFor(key: Exclude<RangeKey, 'custom'>, now = new Date()): DateRange {
  const y = now.getFullYear(), m = now.getMonth()
  const first = (yy: number, mm: number) => isoDate(new Date(yy, mm, 1))
  const last = (yy: number, mm: number) => isoDate(new Date(yy, mm + 1, 0))
  switch (key) {
    case 'this_month': return { key, from: first(y, m), to: last(y, m) }
    case 'last_month': return { key, from: first(y, m - 1), to: last(y, m - 1) }
    case 'last_3': return { key, from: first(y, m - 2), to: last(y, m) }
    case 'ytd': return { key, from: first(y, 0), to: isoDate(now) }
    case 'last_12': return { key, from: first(y, m - 11), to: last(y, m) }
  }
}

export const RANGE_LABELS: Record<RangeKey, string> = {
  this_month: 'This month', last_month: 'Last month', last_3: 'Last 3 months', ytd: 'Year to date',
  last_12: 'Last 12 months', custom: 'Custom',
}

export const isValidIsoDate = (s: string) => {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s)
  if (!m) return false
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]))
  return isoDate(d) === s
}

export const currentYm = (now = new Date()) => `${now.getFullYear()}-${pad(now.getMonth() + 1)}`
export function ymAdd(ym: string, delta: number): string {
  const [y = 0, m = 1] = ym.split('-').map(Number)
  const t = y * 12 + (m - 1) + delta
  return `${Math.floor(t / 12)}-${pad((t % 12) + 1)}`
}
export function ymLabel(ym: string): string {
  const [y = 0, m = 1] = ym.split('-').map(Number)
  return new Date(y, m - 1, 1).toLocaleString(undefined, { month: 'long', year: 'numeric' })
}
export const addDays = (iso: string, n: number) => {
  const [y = 0, m = 1, d = 1] = iso.split('-').map(Number)
  return isoDate(new Date(y, m - 1, d + n))
}
