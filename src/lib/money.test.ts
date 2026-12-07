import { describe, expect, it } from 'vitest'
import { formatMoney, minorToDecimal, mulDecimalToMinor, parseAmount } from './money'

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

describe('mulDecimalToMinor (exact quantity x price)', () => {
  it('multiplies exactly and rounds half-even to the currency exponent', () => {
    expect(mulDecimalToMinor('10', '150.00', 2)).toBe(150_000n)
    expect(mulDecimalToMinor('0.33333333', '10.01', 2)).toBe(334n) // 3.3366666...
    expect(mulDecimalToMinor('0.125', '1', 2)).toBe(12n) // 12.5 -> even
    expect(mulDecimalToMinor('0.135', '1', 2)).toBe(14n) // 13.5 -> even
    expect(mulDecimalToMinor('0.145', '1', 2)).toBe(14n) // 14.5 -> even
    expect(mulDecimalToMinor('0.126', '1', 2)).toBe(13n)
  })
  it('honours the real exponent of the currency, not a guess', () => {
    expect(mulDecimalToMinor('1.5', '1000', 0)).toBe(1500n) // JPY
    expect(mulDecimalToMinor('2.5', '1.0005', 3)).toBe(2501n) // KWD: 2.50125 -> 2501.25
    expect(mulDecimalToMinor('3', '7', 3)).toBe(21_000n)
  })
  it('stays exact where doubles would not', () => {
    expect(mulDecimalToMinor('0.1', '0.2', 2)).toBe(2n)
    expect(mulDecimalToMinor('123456789012', '98765.43210987', 2)).toBe(1_219_326_311_366_723_059n) // checked with Python's decimal module
    expect(mulDecimalToMinor('9007199254740993', '1', 0)).toBe(9_007_199_254_740_993n)
  })
  it('rejects anything that is not a plain decimal', () => {
    for (const bad of ['', '-1', '1e3', '1,5', ' ', 'abc', '.5', '5.']) expect(mulDecimalToMinor(bad, '1', 2), bad).toBeNull()
    expect(mulDecimalToMinor('1', '-2', 2)).toBeNull()
  })
})
