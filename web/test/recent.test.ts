import { describe, expect, it } from 'vitest'
import { dayOf, longOf } from '../src/data/recent'
import type { BarTuple } from '../src/lib/types'

const bar = (time: number, close: number): BarTuple => [time, close, close + 1, close - 1, close, 10]
const HOUR = 3600

describe('the last day', () => {
  it('takes only the bars of the day that ends with the newest', () => {
    const bars = Array.from({ length: 48 }, (_, i) => bar(i * HOUR, i))
    const day = dayOf(bars, 8)!
    expect([day.low, day.high, day.volume]).toEqual([23, 48, 240])
    expect(day.closes.length).toBeLessThanOrEqual(8)
    expect(day.closes.at(-1)).toBe(47)
    expect(dayOf([])).toBeNull()
    expect(day.partial).toBe(false)
    expect(dayOf(bars, 8, 40 * HOUR)!.partial).toBe(true)
    expect(dayOf(bars, 8, 48 * HOUR)!.partial).toBe(false)
  })

  it('looks a week and a month back, when the history goes that far', () => {
    const days = Array.from({ length: 10 }, (_, i) => bar(i * 24 * HOUR, 100 + i))
    expect(longOf(days).week).toBeCloseTo(109 / 102 - 1)
    expect(longOf(days).month).toBeNull()
  })
})
