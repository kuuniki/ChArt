import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ChunkStore, joinChunks } from '../../src/direct/chunks'
import { Coinbase, readCandles } from '../../src/direct/coinbase'
import { Engine } from '../../src/direct/engine'
import { Kraken } from '../../src/direct/kraken'
import { aggregate, baseOf } from '../../src/direct/timeframes'
import { bucketStart } from '../../src/lib/timeframe'
import type { BarTuple } from '../../src/lib/types'

const MONDAY = 1_704_067_200
const DAY = 86400
const HOUR = 3600
const flat = (t: number, p = 10): BarTuple => [t, p, p, p, p, 1]

describe('timeframes', () => {
  it('builds weeks from Monday and four-hour bars from hours', () => {
    const week = aggregate([-2, -1, 0, 1].map((i) => flat(MONDAY + i * DAY, 10 + i)), '1W')
    expect(week).toEqual([
      [MONDAY - 7 * DAY, 8, 9, 8, 9, 2],
      [MONDAY, 10, 11, 10, 11, 2],
    ])
    expect(aggregate([0, 1, 2, 3, 4].map((i) => flat(MONDAY + i * HOUR)), '4h').map((b) => [b[0], b[5]])).toEqual([
      [MONDAY, 4],
      [MONDAY + 4 * HOUR, 1],
    ])
  })

  it('picks the base like the server does', () => {
    const coinbase = ['1m', '5m', '15m', '1h', '1D'] as const
    expect(['30m', '2h', '4h', '1D', '1W'].map((tf) => baseOf(tf as '1h', coinbase))).toEqual([
      '15m',
      '1h',
      '1h',
      '1D',
      '1D',
    ])
  })
})

describe('chunks', () => {
  it('joins stretches that touch and never bridges a gap', () => {
    const old = { from: 0, to: 120, bars: [flat(0), flat(60)] }
    expect(joinChunks(old, { from: 60, to: 180, bars: [flat(60, 11), flat(120)] })).toEqual({
      from: 0,
      to: 180,
      bars: [flat(0), flat(60, 11), flat(120)],
    })
    const later = { from: 180, to: 240, bars: [flat(180)] }
    expect(joinChunks(old, later)).toBe(later)
    expect(joinChunks(later, old)).toBe(later)
  })
})

/** Answers like Coinbase: newest first, both ends inclusive, empty intervals left out. */
function coinbaseServer(has: (t: number, size: number) => boolean) {
  const urls: string[] = []
  const fake = vi.fn(async (input: string) => {
    urls.push(input)
    const url = new URL(input)
    const size = Number(url.searchParams.get('granularity'))
    const [start, end] = [Number(url.searchParams.get('start')), Number(url.searchParams.get('end'))]
    const rows: number[][] = []
    for (let t = Math.ceil(start / size) * size; t <= end; t += size) if (has(t, size)) rows.unshift([t, 9, 12, 10, 11, 1])
    if (rows.length > 300) return new Response('{"message":"too many"}', { status: 400 })
    return Response.json(rows)
  })
  vi.stubGlobal('fetch', fake)
  return urls
}

describe('Coinbase history', () => {
  beforeEach(() => void vi.useFakeTimers({ now: (MONDAY + 100 * DAY + 1234) * 1000, shouldAdvanceTime: true }))
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  async function pageAll(tf: string, limit: number) {
    const engine = new Engine([new Coinbase(new ChunkStore())])
    const all: BarTuple[] = []
    let before: number | null = null
    for (let i = 0; i < 60; i++) {
      const page = await engine.candles('coinbase:X-USD', tf, before, limit)
      all.unshift(...page.bars)
      if (!page.more) return all
      before = page.bars[0]?.[0] ?? before
    }
    throw new Error('never ended')
  }

  it('reads the exchange column order', () => {
    expect(readCandles([[60, 1, 4, 2, 3, 5]])).toEqual([[60, 2, 4, 1, 3, 5]])
  })

  it('pages back to the listing without holes or repeats', async () => {
    const listed = MONDAY + 20 * DAY + 5 * HOUR
    coinbaseServer((t, size) => t + size > listed)
    const bars = await pageAll('1h', 500)
    expect(bars[0]![0]).toBe(listed)
    expect(bars.length).toBe((bars[bars.length - 1]![0] - listed) / HOUR + 1)
    expect(bars.every((b, i) => i === 0 || b[0] === bars[i - 1]![0] + HOUR)).toBe(true)
  })

  it('jumps over a long quiet spell instead of calling it the end', async () => {
    const quietFrom = MONDAY + 5 * DAY
    const quietTo = MONDAY + 90 * DAY
    coinbaseServer((t, size) => t + size > MONDAY && (t < quietFrom || t >= quietTo))
    const bars = await pageAll('15m', 400)
    expect(bars[0]![0]).toBe(MONDAY)
    expect(bars.filter((b) => b[0] < quietFrom).length).toBe(5 * 96)
  })

  it('never shows a week built from part of its days', async () => {
    coinbaseServer(() => true)
    const engine = new Engine([new Coinbase(new ChunkStore())])
    const page = await engine.candles('coinbase:X-USD', '1W', null, 100)
    expect(page.more).toBe(true)
    expect(page.bars.slice(0, -1).every((b) => b[5] === 7)).toBe(true)
    expect(page.bars.every((b) => bucketStart(b[0], '1W') === b[0])).toBe(true)
  })

  it('asks once for closed blocks and always anew, with a fresh address, for the newest', async () => {
    const urls = coinbaseServer(() => true)
    const engine = new Engine([new Coinbase(new ChunkStore())])
    await engine.candles('coinbase:X-USD', '1h', null, 500)
    const first = urls.length
    vi.setSystemTime(Date.now() + 5000)
    await engine.candles('coinbase:X-USD', '1h', null, 500)
    expect(urls.length).toBe(first + 1)
    expect(new Set(urls).size).toBe(urls.length)
  })
})

describe('Kraken history', () => {
  const store = new ChunkStore()
  let first = 0
  beforeEach(() => {
    vi.useFakeTimers({ now: (MONDAY + 100 * DAY + 1234) * 1000, shouldAdvanceTime: true })
    vi.stubGlobal(
      'fetch',
      vi.fn(async (input: string) => {
        const size = Number(new URL(input).searchParams.get('interval')) * 60
        const last = Math.floor(Date.now() / 1000 / size) * size
        const rows: unknown[] = []
        for (let t = Math.max(first, last - 719 * size); t <= last; t += size)
          rows.push([t, '10', '12', '9', '11', '10.5', '1', 3])
        return Response.json({ error: [], result: { 'X/USD': rows, last: 1 } })
      }),
    )
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('keeps bars beyond the newest 720, and stops at a gap', async () => {
    const engine = new Engine([new Kraken(store)])
    const start = (await engine.candles('kraken:X/USD', '1h', null, 1500)).bars[0]![0]
    vi.setSystemTime(Date.now() + 10 * DAY * 1000)
    const grown = await engine.candles('kraken:X/USD', '1h', null, 1500)
    expect(grown.bars[0]![0]).toBe(start)
    expect(grown.bars.length).toBe(960)
    expect(grown.more).toBe(false)
    // Away for longer than 720 hours: the older bars no longer connect.
    vi.setSystemTime(Date.now() + 40 * DAY * 1000)
    const after = await engine.candles('kraken:X/USD', '1h', null, 1500)
    expect(after.bars.length).toBe(720)
    expect(after.more).toBe(false)
  })

  it('says more while the 720 bars are not used up', async () => {
    const engine = new Engine([new Kraken(new ChunkStore())])
    const page = await engine.candles('kraken:X/USD', '15m', null, 500)
    expect([page.bars.length, page.more]).toEqual([500, true])
    const rest = await engine.candles('kraken:X/USD', '15m', page.bars[0]![0], 500)
    expect([rest.bars.length, rest.more]).toEqual([220, false])
    expect(rest.bars[219]![0]).toBe(page.bars[0]![0] - 900)
  })

  it('drops the cut-off first week, but keeps the week of the listing', async () => {
    const engine = new Engine([new Kraken(new ChunkStore())])
    expect((await engine.candles('kraken:X/USD', '1W', null, 500)).bars[0]![5]).toBe(7)
    first = MONDAY + 3 * DAY
    const young = new Engine([new Kraken(new ChunkStore())])
    expect((await young.candles('kraken:X/USD', '1W', null, 500)).bars[0]!.slice(0, 1)).toEqual([MONDAY])
    first = 0
  })
})
