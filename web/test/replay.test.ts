import { signal } from '@preact/signals'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { closedBy, Cut } from '../src/data/replay'
import { SeriesPool, type SeriesFeed } from '../src/data/series'
import { typedTimeframe } from '../src/lib/timeframe'
import type { BarTuple } from '../src/lib/types'

const bar = (t: number): BarTuple => [t, t, t, t, t, 1]
const settle = () => vi.advanceTimersByTimeAsync(0)
const times = (bars: readonly BarTuple[]) => bars.map((b) => b[0])

/** Minutes from `first`, 500 at a time; there is nothing before `first`. */
function market(first: number, last: number) {
  const feed = {
    candles: vi.fn<SeriesFeed['candles']>(async (_s, _t, before, limit) => {
      const end = before ?? last + 60
      const from = Math.max(first, end - limit * 60)
      const bars: BarTuple[] = []
      for (let t = from; t < end; t += 60) bars.push(bar(t))
      return { symbol: 'x:Y', tf: '1m', bars, more: from > first }
    }),
    subscribe: vi.fn(),
    unsubscribe: vi.fn(),
  }
  return { feed, series: new SeriesPool(feed).acquire('x:Y', '1m') }
}

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

it('counts only bars that had closed', () => {
  const bars = [bar(0), bar(60), bar(120)]
  expect([59, 60, 119, 120, 180].map((t) => closedBy(bars, '1m', t))).toEqual([0, 1, 1, 2, 3])
})

describe('replay', () => {
  it('stops at the moment, steps on and back, and does not show live bars', async () => {
    const { series } = market(0, 6000)
    await settle()
    const until = signal(600)
    const cut = new Cut(series, until)
    const heard: string[] = []
    cut.listen({ onChange: (from) => heard.push(`from ${from}`), onRebuild: (why) => heard.push(why) })
    expect(times(cut.bars).at(-1)).toBe(540)
    until.value = 660
    expect(times(cut.bars).at(-1)).toBe(600)
    until.value = 600
    expect(times(cut.bars).at(-1)).toBe(540)
    series.live(bar(6060))
    expect(heard).toEqual(['from 600', 'prepend'])
    cut.close()
    until.value = 900
    expect(heard).toHaveLength(2)
  })
  it('fetches the past it needs before it shows anything', async () => {
    const { series, feed } = market(0, 600000)
    await settle()
    const cut = new Cut(series, signal(300000))
    expect([cut.state.value, cut.bars.length]).toEqual(['loading', 0])
    await vi.runAllTimersAsync()
    expect(cut.state.value).toBe('ready')
    expect(times(cut.bars).at(-1)).toBe(299940)
    expect(cut.bars.length).toBeGreaterThanOrEqual(300)
    expect(feed.candles.mock.calls.length).toBeLessThan(8)
  })
})

describe('going to a date', () => {
  it('loads until the bar is there, or says why not', async () => {
    const { series } = market(0, 900000)
    await settle()
    expect(await series.reach(899000)).toBe('there')
    expect(await series.reach(600000)).toBe('there')
    expect(series.bars[0]![0]).toBeLessThanOrEqual(600000)
    expect(await series.reach(-600000)).toBe('far')
    expect(await series.reach(1000)).toBe('there')
    expect(await series.reach(-60)).toBe('start')
  })
})

it('reads a typed timeframe', () => {
  expect(['15', '60', '240', '4', '4h', '1d', '1D', '1w', '5m', '24', '7', '2m', '1440', ''].map(typedTimeframe)).toEqual(
    ['15m', '1h', '4h', '4h', '4h', '1D', '1D', '1W', '5m', null, null, null, '1D', null],
  )
})
