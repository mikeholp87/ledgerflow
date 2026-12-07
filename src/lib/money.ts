import type { Money } from './types'

/** ISO 4217 exponents the backend supports; refreshed from `currencies_list` at startup. */
const exponents: Record<string, number> = {
  USD: 2, EUR: 2, GBP: 2, THB: 2, CAD: 2, AUD: 2, JPY: 0, SGD: 2, HKD: 2, CHF: 2, CNY: 2, KRW: 0, INR: 2,
  MXN: 2, BRL: 2, NZD: 2, SEK: 2, NOK: 2, DKK: 2, PLN: 2, CZK: 2, HUF: 2, ILS: 2, AED: 2, SAR: 2, ZAR: 2,
  TRY: 2, PHP: 2, IDR: 2, MYR: 2, VND: 0, CLP: 0, ISK: 0, TWD: 2, KWD: 3, BHD: 3, OMR: 3, JOD: 3, TND: 3,
}

export function setExponents(list: { code: string; exponent: number }[]) {
  for (const c of list) exponents[c.code] = c.exponent
}
export const exponentOf = (cur: string) => exponents[cur] ?? 2

/** Exact decimal string of a minor-unit amount, e.g. ("-12345", 2) -> "-123.45". Uses BigInt, never floats. */
export function minorToDecimal(minor: string, exp: number): string {
  const neg = minor.startsWith('-')
  const digits = (neg ? minor.slice(1) : minor).padStart(exp + 1, '0')
  const int = digits.slice(0, digits.length - exp)
  const frac = digits.slice(digits.length - exp)
  return `${neg ? '-' : ''}${int}${exp > 0 ? '.' + frac : ''}`
}

export function formatMoney(m: Money, opts: { sign?: boolean; code?: boolean } = {}): string {
  const exp = exponentOf(m.currency)
  const dec = minorToDecimal(m.minor, exp)
  const neg = dec.startsWith('-')
  const abs = neg ? dec.slice(1) : dec
  let body: string
  try {
    // Intl accepts exact decimal strings (no float round-trip).
    body = new Intl.NumberFormat(undefined, {
      style: 'currency', currency: m.currency, currencyDisplay: opts.code ? 'code' : 'symbol',
      minimumFractionDigits: exp, maximumFractionDigits: exp,
    }).format(abs as unknown as number)
  } catch {
    body = `${abs} ${m.currency}`
  }
  if (neg) return `−${body}`
  return opts.sign && m.minor !== '0' ? `+${body}` : body
}

export const isNegative = (m: Money) => m.minor.startsWith('-')
export const isZero = (m: Money) => BigInt(m.minor) === 0n
export const toNumber = (m: Money) => Number(minorToDecimal(m.minor, exponentOf(m.currency)))

/**
 * Parse user-typed amount into minor units. Accepts "1234.5", "1,234.50", "-12". Rejects extra precision
 * (never rounds silently). Returns null when invalid.
 */
export function parseAmount(input: string, currency: string): Money | null {
  const exp = exponentOf(currency)
  const t = input.trim().replace(/,/g, '')
  const m = /^(-)?(\d+)(?:\.(\d*))?$/.exec(t)
  if (!m) return null
  const [, sign, int = '', fracRaw = ''] = m
  const frac = fracRaw.replace(/0+$/, '').length > exp ? null : fracRaw.padEnd(exp, '0').slice(0, exp)
  if (frac === null) return null
  const minor = BigInt(int + frac) * (sign ? -1n : 1n)
  return { currency, minor: minor.toString() }
}

export const money = (currency: string, minor: string | number | bigint): Money => ({ currency, minor: String(minor) })

/**
 * Exact `a * b` of two plain non-negative decimal strings, rounded half-even to `exp` decimal places and
 * returned as minor units (BigInt arithmetic only, never floats). Returns null for anything that is not
 * a plain decimal (no signs, exponents or separators).
 */
export function mulDecimalToMinor(a: string, b: string, exp: number): bigint | null {
  const plain = /^(\d+)(?:\.(\d+))?$/
  const ma = plain.exec(a.trim()), mb = plain.exec(b.trim())
  if (!ma || !mb) return null
  const [, ai = '', af = ''] = ma, [, bi = '', bf = ''] = mb
  const product = BigInt(ai + af) * BigInt(bi + bf)
  const scale = af.length + bf.length
  if (scale <= exp) return product * 10n ** BigInt(exp - scale)
  const div = 10n ** BigInt(scale - exp)
  const q = product / div, r = product % div, twice = r * 2n
  if (twice > div || (twice === div && q % 2n === 1n)) return q + 1n
  return q
}
