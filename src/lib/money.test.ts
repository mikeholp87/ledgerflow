import { describe, expect, it } from 'vitest'
import { formatMoney, minorToDecimal, parseAmount } from './money'

describe('minorToDecimal', () => {
  it('formats exactly, including beyond 2^53', () => {
    expect(minorToDecimal('12345', 2)).toBe('123.45')
    expect(minorToDecimal('-5', 2)).toBe('-0.05')
    expect(minorToDecimal('500', 0)).toBe('500')
    expect(minorToDecimal('1234', 3)).toBe('1.234')
    expect(minorToDecimal('9223372036854775807', 2)).toBe('92233720368547758.07')
  })
})

describe('parseAmount', () => {
  it('parses valid input', () => {
    expect(parseAmount('1,234.5', 'USD')).toEqual({ currency: 'USD', minor: '123450' })
    expect(parseAmount('-0.07', 'USD')?.minor).toBe('-7')
    expect(parseAmount('500', 'JPY')?.minor).toBe('500')
    expect(parseAmount('1.234', 'KWD')?.minor).toBe('1234')
    expect(parseAmount('1.500', 'USD')?.minor).toBe('150')
  })
  it('never rounds silently and rejects junk', () => {
    expect(parseAmount('1.005', 'USD')).toBeNull()
    expect(parseAmount('1.5', 'JPY')).toBeNull()
    for (const bad of ['', 'abc', '1e3', '--1', '1.2.3', '$5']) expect(parseAmount(bad, 'USD')).toBeNull()
  })
})

describe('formatMoney', () => {
  it('uses a real minus sign and optional plus', () => {
    expect(formatMoney({ currency: 'USD', minor: '-12345' })).toContain('−')
    expect(formatMoney({ currency: 'USD', minor: '12345' }, { sign: true })).toContain('+')
    expect(formatMoney({ currency: 'USD', minor: '0' }, { sign: true })).not.toContain('+')
  })
  it('keeps zero-decimal currencies whole', () => {
    expect(formatMoney({ currency: 'JPY', minor: '1500' })).not.toContain('.')
  })
})
