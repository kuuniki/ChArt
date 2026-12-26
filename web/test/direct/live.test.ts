import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Engine } from '../../src/direct/engine'
import type { Feed, FeedEvents } from '../../src/direct/feed'
import type { BarTuple } from '../../src/lib/types'

const T = 1_704_067_200
type Bar = { type: string; tf: string; bar: BarTuple; closed: boolean }

function setup(live: 'trades' | 'bars' = 'trades') {
  let events!: FeedEvents
  const recent = vi.fn(async (): Promise<BarTuple[]> => [])
  const want = vi.fn()
  const feed: Feed = {
    id: 'x',
    name: 'X',
    notes: '',
    native: ['1m', '1h', '1D'],
    live,
    symbols: async () => [],
    history: async () => ({ bars: [], from: 0, end: true }),
    recent,
    start: (e) => (events = e),
    want,
  }
  const engine = new Engine([feed])
  const got: Bar[] = []
  const sink = (m: object) => void got.push(m as Bar)
  const detach = engine.attach(sink)
  return { engine, events, recent, want, got, sink, detach, bars: () => got.filter((m) => m.type === 'bar') }
}
const settle = () => vi.advanceTimersByTimeAsync(300)

describe('live bars', () => {
  beforeEach(() => void vi.useFakeTimers({ now: (T + 30) * 1000 }))
  afterEach(() => void vi.useRealTimers())

  it('lays trades that arrive during the fetch over the exchange bar without doubling volume', async () => {
    const s = setup()
    s.engine.subscribe(s.sink, 'x:A', '1m')
    let answer!: (b: BarTuple[]) => void
    s.recent.mockReturnValueOnce(new Promise((ok) => (answer = ok)))
    s.events.ready('A')
    s.events.trade('A', T + 30, 13, 2)
    expect(s.bars()).toEqual([])
    answer([[T, 10, 12, 9, 11, 5]])
    await settle()
    expect(s.bars().pop()).toMatchObject({ bar: [T, 10, 13, 9, 13, 5], closed: false })
    s.events.trade('A', T + 31, 8, 0.5)
    await settle()
    expect(s.bars().pop()!.bar).toEqual([T, 10, 13, 8, 8, 5.5])
  })

  it('closes on the next trade, ignores late trades and then takes the exchange version', async () => {
    const s = setup()
    s.recent.mockResolvedValueOnce([[T, 10, 12, 9, 11, 5]])
    s.engine.subscribe(s.sink, 'x:A', '1m')
    s.events.ready('A')
    await settle()
    s.got.length = 0
    vi.setSystemTime((T + 60) * 1000)
    s.events.trade('A', T + 60, 20, 1)
    expect(s.bars()[0]).toMatchObject({ bar: [T, 10, 12, 9, 11, 5], closed: true })
    s.events.trade('A', T + 59.9, 99, 1)
    await settle()
    expect(s.bars().pop()).toMatchObject({ bar: [T + 60, 20, 20, 20, 20, 1], closed: false })
    s.recent.mockResolvedValueOnce([
      [T, 10, 99, 9, 99, 6],
      [T + 60, 20, 20, 20, 20, 1],
    ])
    await vi.advanceTimersByTimeAsync(5500)
    expect(s.bars().pop()).toMatchObject({ bar: [T, 10, 99, 9, 99, 6], closed: true })
  })

  it('closes a quiet bar by the clock, once', async () => {
    const s = setup()
    s.recent.mockResolvedValue([[T, 10, 12, 9, 11, 5]])
    s.engine.subscribe(s.sink, 'x:A', '1m')
    s.events.ready('A')
    await settle()
    await vi.advanceTimersByTimeAsync(300_000)
    expect(s.bars().filter((m) => m.closed).length).toBe(1)
  })

  it('folds closed base bars into the forming one', async () => {
    vi.setSystemTime((T + 2 * 86400) * 1000)
    const s = setup('bars')
    s.engine.subscribe(s.sink, 'x:A', '1W')
    s.events.bar('A', '1D', [T - 86400, 1, 1, 1, 1, 1])
    s.events.bar('A', '1D', [T, 10, 12, 9, 11, 5])
    s.events.bar('A', '1D', [T + 86400, 11, 15, 10, 14, 2])
    await settle()
    expect(s.bars().filter((m) => m.closed).map((m) => m.bar[0])).toEqual([T - 7 * 86400])
    expect(s.bars().pop()!.bar).toEqual([T, 10, 15, 9, 14, 7])
  })

  it('shows a lone trade at once', async () => {
    const s = setup()
    s.recent.mockResolvedValueOnce([[T, 10, 12, 9, 11, 5]])
    s.engine.subscribe(s.sink, 'x:A', '1m')
    s.events.ready('A')
    await settle()
    s.got.length = 0
    s.events.trade('A', T + 31, 13, 1)
    // No timer ran: nothing held it back.
    expect(s.bars().map((m) => m.bar)).toEqual([[T, 10, 13, 9, 13, 6]])
  })

  it('sends a burst once a frame and ends with the newest', async () => {
    const s = setup('bars')
    s.engine.subscribe(s.sink, 'x:A', '1m')
    for (let i = 0; i < 100; i++) {
      s.events.bar('A', '1m', [T, 10, 200, 9, 10 + i, i])
      await vi.advanceTimersByTimeAsync(4)
    }
    await settle()
    // 400 ms of updates, one every 16 ms at most.
    expect(s.bars().length).toBeGreaterThan(20)
    expect(s.bars().length).toBeLessThanOrEqual(27)
    expect(s.bars().pop()!.bar[4]).toBe(109)
  })

  it('keeps prices for a list to five a second', async () => {
    const s = setup()
    s.engine.setQuotes(s.sink, ['x:A'])
    for (let i = 0; i < 100; i++) {
      s.events.quote('A', 10 + i, 9)
      await vi.advanceTimersByTimeAsync(10)
    }
    await settle()
    const quotes = s.got.filter((m) => m.type === 'quote') as unknown as { last: number }[]
    expect(quotes.length).toBeLessThanOrEqual(7)
    expect(quotes.pop()!.last).toBe(109)
  })

  it('goes on when the clock of the device is set back', async () => {
    const s = setup('bars')
    s.engine.subscribe(s.sink, 'x:A', '1m')
    s.events.bar('A', '1m', [T, 10, 12, 9, 11, 1])
    vi.setSystemTime((T - 3600) * 1000)
    s.events.bar('A', '1m', [T, 10, 12, 9, 12, 2])
    expect(s.bars().pop()!.bar[4]).toBe(12)
  })

  it('works when the market had no trades at first', async () => {
    const s = setup()
    s.engine.subscribe(s.sink, 'x:A', '1m')
    s.events.ready('A')
    await settle()
    s.events.trade('A', T + 31, 5, 1)
    await settle()
    expect(s.bars().pop()!.bar).toEqual([T, 5, 5, 5, 5, 1])
  })

  it('asks for a resync after a reconnect and lets go after the linger', async () => {
    const s = setup()
    s.engine.subscribe(s.sink, 'x:A', '4h')
    s.events.reconnected()
    await vi.advanceTimersByTimeAsync(1000)
    expect(s.got).toContainEqual({ type: 'resync', symbol: 'x:A', tf: '4h' })
    expect([...s.want.mock.lastCall![0].bars.keys()]).toEqual(['A'])
    s.detach()
    await vi.advanceTimersByTimeAsync(29000)
    expect(s.want.mock.lastCall![0].bars.size).toBe(1)
    await vi.advanceTimersByTimeAsync(2000)
    expect(s.want.mock.lastCall![0].bars.size).toBe(0)
  })
})
