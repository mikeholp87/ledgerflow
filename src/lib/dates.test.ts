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

import { addDays, ymAdd } from './dates'
describe('month helpers', () => {
  it('moves across year boundaries', () => {
    expect(ymAdd('2026-12', 1)).toBe('2027-01')
    expect(ymAdd('2026-01', -1)).toBe('2025-12')
    expect(ymAdd('2026-03', -15)).toBe('2024-12')
  })
  it('adds days across month ends', () => {
    expect(addDays('2026-02-27', 3)).toBe('2026-03-02')
    expect(addDays('2024-02-28', 2)).toBe('2024-03-01')
  })
})
