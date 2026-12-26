import { describe, expect, it } from 'vitest'
import { closesAt } from '../src/chart/rivals'
import type { BarTuple } from '../src/lib/types'
import { migrateWorkspace } from '../src/lib/workspace'

const bar = (t: number, c: number): BarTuple => [t, c, c, c, c, 1]

describe('comparing two symbols', () => {
  const mine = [0, 60, 120, 180, 240].map((t) => bar(t, 1))
  const other = [bar(60, 6), bar(90, 9), bar(240, 24), bar(300, 30)]
  it('uses the times of the chart and keeps the last price of a closed market', () => {
    expect(closesAt(mine, other)).toEqual([NaN, 6, 9, 9, 24])
  })
  it('gives the same from any bar on', () => {
    for (let i = 0; i <= mine.length; i++) expect(closesAt(mine, other, i)).toEqual(closesAt(mine, other).slice(i))
    expect(closesAt(mine, [])).toEqual([NaN, NaN, NaN, NaN, NaN])
  })
  it('is saved with the chart, at most three', () => {
    const compare = ['a:A', 'b:B', 'bad', 'c:C', 'd:D'].map((symbol) => ({ symbol }))
    const w = migrateWorkspace({ layouts: [{ id: 'x', charts: [{ id: 'c', symbol: 'a:X', tf: '1h', compare }] }] }, [])
    expect(w.layouts[0]!.charts[0]!.compare.map((r) => r.symbol)).toEqual(['a:A', 'b:B', 'c:C'])
    expect(new Set(w.layouts[0]!.charts[0]!.compare.map((r) => r.color)).size).toBe(3)
  })
  it('moves a colour saved before the palette changed to the one that took its place', () => {
    const compare = [
      { symbol: 'a:A', color: '#5AA9F5' },
      { symbol: 'b:B', color: '#123456' },
    ]
    const w = migrateWorkspace({ layouts: [{ id: 'x', charts: [{ id: 'c', symbol: 'a:X', tf: '1h', compare }] }] }, [])
    expect(w.layouts[0]!.charts[0]!.compare.map((r) => r.color)).toEqual(['#3790c9', '#123456'])
  })
})
