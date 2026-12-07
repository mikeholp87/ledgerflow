import { describe, expect, it } from 'vitest'
import { isValidIsoDate, rangeFor } from './dates'

describe('dates', () => {
  it('validates real calendar dates', () => {
    expect(isValidIsoDate('2026-02-28')).toBe(true)
    expect(isValidIsoDate('2026-02-30')).toBe(false)
    expect(isValidIsoDate('2024-02-29')).toBe(true)
    expect(isValidIsoDate('02/03/2026')).toBe(false)
  })
  it('builds ranges across year boundaries', () => {
    const r = rangeFor('last_month', new Date(2026, 0, 15))
    expect([r.from, r.to]).toEqual(['2025-12-01', '2025-12-31'])
    const y = rangeFor('last_12', new Date(2026, 5, 10))
    expect([y.from, y.to]).toEqual(['2025-07-01', '2026-06-30'])
  })
})
