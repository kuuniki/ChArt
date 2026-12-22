import { describe, expect, it } from 'vitest'
import { applyLive, cleanBars, mergeOlder, mergeRecent } from '../src/lib/bars'
import type { BarTuple } from '../src/lib/types'

const bar = (t: number, c = t): BarTuple => [t, c, c, c, c, 1]
const times = (bars: readonly BarTuple[]) => bars.map((b) => b[0])

describe('live bars', () => {
  it('replaces the forming bar and appends the next one', () => {
    const bars = [bar(60), bar(120)]
    expect(applyLive(bars, bar(120, 5))).toBe(1)
    expect(applyLive(bars, bar(180))).toBe(2)
    expect(bars[1]![4]).toBe(5)
    expect(times(bars)).toEqual([60, 120, 180])
  })
  it('corrects a closed bar that arrives after the next one opened', () => {
    const bars = [bar(60), bar(120), bar(180)]
    expect(applyLive(bars, bar(120, 9))).toBe(1)
    expect(bars[1]![4]).toBe(9)
    expect(bars).toHaveLength(3)
  })
  it('fills a skipped bar in order and ignores anything before the start', () => {
    const bars = [bar(60), bar(180)]
    expect(applyLive(bars, bar(120))).toBe(1)
    expect(applyLive(bars, bar(0))).toBe(-1)
    expect(times(bars)).toEqual([60, 120, 180])
  })
})

describe('pages', () => {
  it('prepends older bars without repeating the seam', () => {
    expect(times(mergeOlder([bar(180), bar(240)], [bar(60), bar(120), bar(180, 99)]))).toEqual([60, 120, 180, 240])
    expect(mergeOlder([bar(180, 1)], [bar(180, 99)])[0]![4]).toBe(1)
  })
  it('lays a fresh page over held bars and keeps the older ones', () => {
    const r = mergeRecent([bar(60), bar(120, 1), bar(180, 1)], [bar(120, 2), bar(180, 2), bar(240, 2)])
    expect(times(r.bars)).toEqual([60, 120, 180, 240])
    expect(r.bars[1]![4]).toBe(2)
    expect(r.replaced).toBe(false)
  })
  it('drops held bars when the fresh page may leave a hole', () => {
    const r = mergeRecent([bar(60), bar(120)], [bar(600), bar(660)])
    expect(times(r.bars)).toEqual([600, 660])
    expect(r.replaced).toBe(true)
  })
  it('keeps a bar that is newer than the page', () => {
    expect(times(mergeRecent([bar(60), bar(120), bar(180)], [bar(60), bar(120)]).bars)).toEqual([60, 120, 180])
  })
  it('sorts, removes repeats and rejects damaged rows', () => {
    expect(times(cleanBars([bar(120), bar(60), bar(120), [1, 2], null, [1, 2, 3, NaN, 5, 6]]))).toEqual([60, 120])
  })
})
