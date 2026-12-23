import { describe, expect, it } from 'vitest'
import { heikin, type Averaged } from '../src/chart/types'
import type { BarTuple } from '../src/lib/types'
import { migrateWorkspace } from '../src/lib/workspace'

const bars: BarTuple[] = [
  [0, 10, 14, 8, 12, 1],
  [60, 12, 16, 11, 15, 1],
  [120, 15, 15, 9, 10, 1],
]

describe('Heikin Ashi', () => {
  it('averages each bar and starts it in the middle of the one before', () => {
    const out: Averaged[] = []
    heikin(bars, out)
    expect(out[0]).toEqual([11, 14, 8, 11])
    expect(out[1]).toEqual([11, 16, 11, 13.5])
    expect(out[2]).toEqual([12.25, 15, 9, 12.25])
  })
  it('gives the same when only the last bars are worked out again', () => {
    const all: Averaged[] = []
    heikin(bars, all)
    const live: Averaged[] = []
    heikin([...bars.slice(0, 2), [120, 15, 15, 14, 14, 1]], live)
    heikin(bars, live, 2)
    expect(live).toEqual(all)
  })
})

it('keeps a known chart type and falls back to candles', () => {
  const layout = (type: unknown) => ({ layouts: [{ id: 'a', charts: [{ id: 'c', symbol: 'kraken:BTC/USD', tf: '1h', type }] }] })
  expect(migrateWorkspace(layout('area'), []).layouts[0]!.charts[0]!.type).toBe('area')
  expect(migrateWorkspace(layout('renko'), []).layouts[0]!.charts[0]!.type).toBe('candles')
})
