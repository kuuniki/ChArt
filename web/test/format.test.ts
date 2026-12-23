import { describe, expect, it } from 'vitest'
import {
  formatAxisMark,
  formatCountdown,
  formatPercent,
  formatPrice,
  formatStamp,
  formatVolume,
  guessTick,
  symbolParts,
  tickDigits,
  formatWhen,
} from '../src/lib/format'
import { bucketStart } from '../src/lib/timeframe'

describe('formatting', () => {
  it('reads decimals from the tick', () => {
    expect([1, 0.1, 0.01, 0.25, 0.5, 1e-8, 5, 0.00001].map(tickDigits)).toEqual([0, 1, 2, 2, 1, 8, 0, 5])
    expect([0, NaN, -1].map(tickDigits)).toEqual([2, 2, 2])
  })
  it('writes prices', () => {
    expect(formatPrice(97123.4, 0.01)).toBe('97,123.40')
    expect(formatPrice(0.0000221, 1e-8)).toBe('0.00002210')
    expect(formatPrice(-1.5, 0.1)).toBe('\u22121.5')
    expect(tickDigits(guessTick(0.0000221))).toBeGreaterThanOrEqual(8)
  })
  it('writes changes, volumes and countdowns', () => {
    expect([0.0123, -0.0123, 0.000001, -0.000001].map(formatPercent)).toEqual(['+1.23%', '\u22121.23%', '0.00%', '0.00%'])
    expect([0, 0.5, 12.345, 999.95, 1500, 2.5e6, 999999].map(formatVolume)).toEqual([
      '0',
      '0.5000',
      '12.35',
      '1.00K',
      '1.50K',
      '2.50M',
      '1.00M',
    ])
    expect([5, 65, 3661, 90061, -4].map(formatCountdown)).toEqual(['00:05', '01:05', '1:01:01', '1d 01h', '00:00'])
  })
  it('shows daily bars on their UTC date in every zone', () => {
    const t = Date.UTC(2026, 0, 5) / 1000
    expect(formatStamp(t, 'local', true)).toBe('Mon 5 Jan 2026')
    expect(formatStamp(t, 'utc', false)).toBe('Mon 5 Jan 2026  00:00')
    expect([0, 1, 2, 3].map((k) => formatAxisMark(t, k, 'utc', false))).toEqual(['2026', 'Jan', '5', '00:00'])
  })
  it('splits symbols it knows nothing about', () => {
    expect(symbolParts('kraken:BTC/USD')).toEqual({ base: 'BTC', quote: 'USD' })
    expect(symbolParts('coinbase:ETH-EUR')).toEqual({ base: 'ETH', quote: 'EUR' })
  })
  it('starts weeks on Monday', () => {
    const wed = Date.UTC(2026, 11, 23, 15) / 1000
    expect(new Date(bucketStart(wed, '1W') * 1000).toISOString()).toBe('2026-12-21T00:00:00.000Z')
    expect(new Date(bucketStart(wed, '4h') * 1000).toISOString()).toBe('2026-12-23T12:00:00.000Z')
  })
})

describe('formatWhen', () => {
  const now = Date.UTC(2026, 2, 11, 14, 30) / 1000
  it.each([
    [now - 3600, '13:30'],
    [now - 86400, '10 Mar 14:30'],
    [now - 400 * 86400, '4 Feb 2025'],
  ])('says %s shortly', (t, text) => expect(formatWhen(t, 'utc', now)).toBe(text))
})
