import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError } from '../src/data/api'
import { SeriesPool, type SeriesFeed } from '../src/data/series'
import type { BarTuple, CandlesResponse } from '../src/lib/types'

const bar = (t: number, c = t): BarTuple => [t, c, c, c, c, 1]
const page = (bars: BarTuple[], more = true): CandlesResponse => ({ symbol: 'x:Y', tf: '1m', bars, more })
const settle = () => vi.advanceTimersByTimeAsync(0)

function setup() {
  const replies: { before: number | null; ok: (p: CandlesResponse) => void; fail: (e: Error) => void }[] = []
  const feed = {
    candles: vi.fn<SeriesFeed['candles']>(
      (_s, _t, before) => new Promise((ok, fail) => replies.push({ before, ok, fail })),
    ),
    subscribe: vi.fn(),
    unsubscribe: vi.fn(),
  }
  return { feed, replies, pool: new SeriesPool(feed) }
}

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

describe('series', () => {
  it('keeps a live bar that arrived while the first page was loading', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    s.live(bar(120, 777))
    replies[0]!.ok(page([bar(60), bar(120, 5)]))
    await settle()
    expect(s.bars.map((b) => b[4])).toEqual([60, 777])
    expect(s.state.value).toBe('ready')
  })
  it('shows an error, then recovers on retry', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    replies[0]!.fail(new Error('No route'))
    await settle()
    expect([s.state.value, s.error]).toEqual(['error', 'No route'])
    void s.refresh()
    replies[1]!.ok(page([bar(60)]))
    await settle()
    expect(s.state.value).toBe('ready')
  })
  it('loads older pages once at a time and stops at the end', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    replies[0]!.ok(page([bar(180)]))
    await settle()
    void s.loadOlder()
    void s.loadOlder()
    expect(replies).toHaveLength(2)
    expect(replies[1]!.before).toBe(180)
    replies[1]!.ok(page([bar(60), bar(120)], false))
    await settle()
    expect(s.older.value).toBe('end')
    void s.loadOlder()
    expect(replies).toHaveLength(2)
    expect(s.bars).toHaveLength(3)
  })
  it('does not spin when the server promises more but sends nothing', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    replies[0]!.ok(page([bar(180)]))
    await settle()
    void s.loadOlder()
    replies[1]!.ok(page([], true))
    await settle()
    expect(s.older.value).toBe('error')
  })
  it('shares one subscription and lets go after a pause', async () => {
    const { pool, feed, replies } = setup()
    const a = pool.acquire('x:Y', '1m')
    const b = pool.acquire('x:Y', '1m')
    replies[0]!.ok(page([bar(60)]))
    await settle()
    expect(a).toBe(b)
    expect(feed.subscribe).toHaveBeenCalledTimes(1)
    pool.release(a)
    pool.release(b)
    vi.advanceTimersByTime(10000)
    expect(pool.acquire('x:Y', '1m')).toBe(a)
    pool.release(a)
    vi.advanceTimersByTime(31000)
    expect(feed.unsubscribe).toHaveBeenCalledTimes(1)
    expect(pool.get('x:Y', '1m')).toBeUndefined()
  })

  it('knows from which bar on the volume is partial', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    replies[0]!.ok({ ...page([bar(60), bar(120), bar(180)]), partial_from: 120 })
    await settle()
    expect([s.partialFrom, s.partial.value]).toEqual([120, true])
    s.live(bar(240), true)
    s.live(bar(120), false) // the full volume of this bar has arrived
    expect(s.partialFrom).toBe(180)
    void s.refresh()
    s.live(bar(300), true)
    replies[1]!.ok(page([bar(120), bar(180), bar(240)]))
    await settle()
    expect(s.partialFrom).toBe(300)
    s.live(bar(300), false)
    expect(s.partial.value).toBe(false)
  })
  it('says when the source needs keys', async () => {
    const { pool, replies } = setup()
    const s = pool.acquire('x:Y', '1m')
    replies[0]!.fail(new ApiError(424, 'Add keys'))
    await settle()
    expect(s.needsKeys).toBe(true)
  })
})
