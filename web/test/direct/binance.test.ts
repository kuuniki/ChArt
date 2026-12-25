import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Binance, readKlines, REST, WS } from '../../src/direct/binance'
import { Catalog } from '../../src/direct/catalog'
import { ChunkStore } from '../../src/direct/chunks'
import { Engine } from '../../src/direct/engine'
import type { FeedEvents } from '../../src/direct/feed'
import { bucketStart } from '../../src/lib/timeframe'
import type { BarTuple } from '../../src/lib/types'

const MONDAY = 1_704_067_200
const DAY = 86400
const HOUR = 3600
const SIZES: Record<string, number> = { '1m': 60, '5m': 300, '15m': 900, '30m': 1800, '1h': HOUR, '2h': 7200, '4h': 14400, '1d': DAY }

interface Fake {
  /** Whether the interval that opens at `t` saw a trade. Binance sends a flat candle for one that did not. */
  traded?: (t: number, size: number) => boolean
  /** Nothing exists before this time. */
  listed?: number
  /** Addresses that answer at all. */
  up?: readonly string[]
  /** Other paths, by name. A number is an HTTP error. */
  routes?: Record<string, unknown>
}

/**
 * Binance sends its refusals without the header that lets a page read them. The browser then reports a
 * failed request, as it does for an address that is not there.
 */
const unreadable = (): never => {
  throw new TypeError('Failed to fetch')
}

/** Answers like Binance: oldest first, times in milliseconds, at most `limit` rows, from `startTime` on or up to `endTime`. */
function binance({ traded = () => true, listed = 0, up = REST, routes = {} }: Fake = {}) {
  const asked: string[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const url = new URL(input)
      asked.push(input)
      if (!up.includes(url.origin)) return unreadable()
      if (url.pathname === '/api/v3/ping') return Response.json({})
      if (url.pathname in routes) {
        const answer = routes[url.pathname]
        if (answer === 'never') return new Promise<Response>(() => {})
        return typeof answer === 'number' ? unreadable() : Response.json(answer)
      }
      // Every name, trading or not.
      if (url.pathname === '/api/v3/ticker/price') return Response.json([{ symbol: 'XUSDT', price: '11' }, { symbol: 'OLDUSDT', price: '1' }])
      if (url.pathname !== '/api/v3/klines') return unreadable()
      const q = url.searchParams
      const size = SIZES[q.get('interval') ?? '']
      const limit = Number(q.get('limit') ?? 500)
      if (q.get('symbol') !== 'XUSDT' || !size || limit > 1000) return unreadable()
      const born = Math.floor(listed / size) * size
      const newest = Math.floor(Date.now() / 1000 / size) * size
      const until = q.has('endTime') ? Math.min(newest, Math.floor(Number(q.get('endTime')) / 1000 / size) * size) : newest
      const first = q.has('startTime')
        ? Math.max(born, Math.ceil(Number(q.get('startTime')) / 1000 / size) * size)
        : Math.max(born, until - (limit - 1) * size)
      const rows: unknown[][] = []
      for (let t = first; t <= until && rows.length < limit; t += size)
        rows.push(
          traded(t, size)
            ? [t * 1000, '10', '12', '9', '11', '1.5', (t + size) * 1000 - 1, '16', 3, '1', '11', '0']
            : [t * 1000, '11', '11', '11', '11', '0', (t + size) * 1000 - 1, '0', 0, '0', '0', '0'],
        )
      return Response.json(rows)
    }),
  )
  return asked
}

const klines = (asked: readonly string[]) => asked.filter((u) => u.includes('/klines'))

describe('Binance history', () => {
  beforeEach(() => void vi.useFakeTimers({ now: (MONDAY + 100 * DAY + 1234) * 1000, shouldAdvanceTime: true }))
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  async function pageAll(tf: string, limit: number) {
    const engine = new Engine([new Binance(new ChunkStore())])
    const all: BarTuple[] = []
    let before: number | null = null
    for (let i = 0; i < 60; i++) {
      const page = await engine.candles('binance:XUSDT', tf, before, limit)
      expect(page.bars.length > 0 || !page.more).toBe(true)
      all.unshift(...page.bars)
      if (!page.more) return all
      before = page.bars[0]![0]
    }
    throw new Error('never ended')
  }

  it('reads the exchange columns and drops the candle of an interval without trades', () => {
    expect(
      readKlines([
        [60000, '2', '4', '1', '3', '5.5', 119999, '16', 7, '1', '3', '0'],
        [120000, '3', '3', '3', '3', '0', 179999, '0', 0, '0', '0', '0'],
        'nonsense',
      ]),
    ).toEqual([[60, 2, 4, 1, 3, 5.5]])
  })

  it('pages back to the listing without holes or repeats', async () => {
    const listed = MONDAY + 20 * DAY + 5 * HOUR
    binance({ listed })
    const bars = await pageAll('1h', 500)
    expect(bars[0]![0]).toBe(listed)
    expect(bars.length).toBe((bars[bars.length - 1]![0] - listed) / HOUR + 1)
    expect(bars.every((b, i) => i === 0 || b[0] === bars[i - 1]![0] + HOUR)).toBe(true)
    expect(bars[bars.length - 1]![0]).toBe(bucketStart(Date.now() / 1000, '1h'))
  })

  it('jumps over a long quiet spell instead of calling it the end', async () => {
    const quietFrom = MONDAY + 5 * DAY
    const quietTo = MONDAY + 90 * DAY
    const asked = binance({ listed: MONDAY, traded: (t) => t < quietFrom || t >= quietTo })
    const bars = await pageAll('15m', 400)
    expect(bars[0]![0]).toBe(MONDAY)
    expect(bars.filter((b) => b[0] < quietFrom).length).toBe(5 * 96)
    expect(bars.some((b) => b[0] >= quietFrom && b[0] < quietTo)).toBe(false)
    // Eighty-five days are about eight blocks of this size. Walking through them would ask for each.
    expect(klines(asked).length).toBeLessThan(12)
  })

  it('never shows a week built from part of its days', async () => {
    binance()
    const engine = new Engine([new Binance(new ChunkStore())])
    const page = await engine.candles('binance:XUSDT', '1W', null, 100)
    expect(page.more).toBe(true)
    expect(page.bars.slice(0, -1).every((b) => b[5] === 10.5)).toBe(true)
    expect(page.bars.every((b) => bucketStart(b[0], '1W') === b[0])).toBe(true)
  })

  it('builds the timeframes Binance has no need to be asked for from the largest that fits', async () => {
    const asked = binance()
    const engine = new Engine([new Binance(new ChunkStore())])
    expect((await engine.candles('binance:XUSDT', '4h', null, 300)).bars.length).toBe(300)
    expect(klines(asked).every((u) => u.includes('interval=4h'))).toBe(true)
  })

  it('asks once for closed blocks and always anew for the newest', async () => {
    const asked = binance()
    const engine = new Engine([new Binance(new ChunkStore())])
    const first = await engine.candles('binance:XUSDT', '1h', null, 500)
    expect(first.bars.length).toBe(500)
    const before = klines(asked).length
    expect(before).toBeLessThanOrEqual(2)
    vi.setSystemTime(Date.now() + 5000)
    await engine.candles('binance:XUSDT', '1h', null, 500)
    expect(klines(asked).length).toBe(before + 1)
    // Addresses that give prices and nothing else come first.
    expect(klines(asked).every((u) => u.startsWith(REST[0]!))).toBe(true)
  })

  it('uses the next address when the first does not answer', async () => {
    const asked = binance({ up: [REST[1]!] })
    const engine = new Engine([new Binance(new ChunkStore())])
    expect((await engine.candles('binance:XUSDT', '1h', null, 100)).bars.length).toBe(100)
    expect(klines(asked).every((u) => u.startsWith(REST[1]!))).toBe(true)
  })

  it('says at once that it cannot be reached, and leaves it alone for a minute', async () => {
    const asked = binance({ up: [] })
    const engine = new Engine([new Binance(new ChunkStore())])
    const fails = () => engine.candles('binance:XUSDT', '1h', null, 100).then(() => 'worked', (e: { status: number; message: string }) => `${e.status} ${e.message}`)
    expect(await fails()).toMatch(/^502 Binance could not be reached from here/)
    expect(asked.length).toBe(2)
    expect(await fails()).toMatch(/^502 /)
    expect(asked.length).toBe(2)
    vi.setSystemTime(Date.now() + 61000)
    await fails()
    expect(asked.length).toBe(4)
  })

  const outcome = (engine: Engine, symbol: string) =>
    engine.candles(symbol, '1h', null, 100).then(
      () => 'worked',
      (e: { status: number; message: string }) => `${e.status} ${e.message}`,
    )

  it('tells an unknown symbol from a lost connection, though Binance answers both the same way', async () => {
    const asked = binance()
    const engine = new Engine([new Binance(new ChunkStore())])
    const began = Date.now()
    expect(await outcome(engine, 'binance:NOPEUSDT')).toBe('404 Binance does not list this symbol.')
    // The answer does not wait for the tries of the candles to run out.
    expect(Date.now() - began).toBeLessThan(500)
    // A name that Binance cannot even read is not asked about at all.
    expect(await outcome(engine, 'binance:X-USDT')).toBe('404 Binance does not list this symbol.')
    await vi.advanceTimersByTimeAsync(20000)
    const before = asked.length
    expect(await outcome(engine, 'binance:NOPEUSDT')).toBe('404 Binance does not list this symbol.')
    expect(asked.length).toBe(before)
    // A symbol that answered once is not checked again.
    expect(await outcome(engine, 'binance:XUSDT')).toBe('worked')
    expect(asked.filter((u) => u.includes('/ticker/price')).length).toBe(1)
  })

  it('does not hold the other charts back while it finds out about an unknown symbol', async () => {
    binance({ routes: { '/api/v3/ticker/price': 'never' } })
    const engine = new Engine([new Binance(new ChunkStore())])
    void outcome(engine, 'binance:NOPEUSDT')
    await vi.advanceTimersByTimeAsync(1000)
    const began = Date.now()
    expect(await outcome(engine, 'binance:XUSDT')).toBe('worked')
    expect(Date.now() - began).toBeLessThan(500)
  })

  it('calls it a lost connection when the names cannot be had either', async () => {
    binance({ routes: { '/api/v3/ticker/price': 500 } })
    const engine = new Engine([new Binance(new ChunkStore())])
    const answer = outcome(engine, 'binance:NOPEUSDT')
    await vi.advanceTimersByTimeAsync(30000)
    expect(await answer).toMatch(/^502 Binance could not be reached/)
  })
})

describe('the markets of Binance', () => {
  beforeEach(() => void vi.useFakeTimers())
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  const market = (symbol: string, baseAsset: string, quoteAsset: string, tickSize = '0.01000000', status = 'TRADING') => ({
    symbol,
    status,
    baseAsset,
    quoteAsset,
    filters: [{ filterType: 'PRICE_FILTER', minPrice: '0.01', maxPrice: '1000000', tickSize }, { filterType: 'LOT_SIZE', stepSize: '0.0001' }],
  })
  const info = { symbols: [market('ETHUSDT', 'ETH', 'USDT'), market('PEPEUSDT', 'PEPE', 'USDT', '0.00000001'), market('OLDUSDT', 'OLD', 'USDT', '0.01', 'BREAK'), market('币USDT', '币', 'USDT')] }

  async function list(feed: Binance) {
    const job = feed.symbols()
    await vi.advanceTimersByTimeAsync(30000)
    return (await job).map((s) => [s.id, s.name, s.tick, s.kind, s.volume])
  }

  it('come with how much each trades, and without those that are paused or that an address cannot hold', async () => {
    const asked = binance({
      routes: {
        '/api/v3/exchangeInfo': info,
        '/api/v3/ticker/24hr': [
          { symbol: 'ETHUSDT', volume: '412345.6', quoteVolume: '1', count: 5 },
          { symbol: 'PEPEUSDT', volume: '' },
        ],
      },
    })
    expect(await list(new Binance(new ChunkStore()))).toEqual([
      ['binance:ETHUSDT', 'Ethereum', 0.01, 'crypto', 412345.6],
      ['binance:PEPEUSDT', 'Pepe', 0.00000001, 'crypto', undefined],
    ])
    expect(asked.some((u) => u.includes('symbolStatus=TRADING'))).toBe(true)
  })

  it('never lose their list to the volumes', async () => {
    for (const volumes of [500, 'never']) {
      binance({ routes: { '/api/v3/exchangeInfo': info, '/api/v3/ticker/24hr': volumes } })
      expect((await list(new Binance(new ChunkStore()))).map((s) => [s[0], s[4]])).toEqual([
        ['binance:ETHUSDT', undefined],
        ['binance:PEPEUSDT', undefined],
      ])
    }
  })

  it('do not cost the search its other exchanges where Binance cannot be reached', async () => {
    binance({ up: [] })
    const other = { id: 'x', symbols: async () => [{ id: 'x:ETH-USD', provider: 'x', base: 'ETH', quote: 'USD', name: 'Ethereum', tick: 0.01, kind: 'crypto' }] }
    const catalog = new Catalog([other as never, new Binance(new ChunkStore())], new ChunkStore())
    expect((await catalog.search('eth', 10)).map((s) => s.id)).toEqual(['x:ETH-USD'])
  })
})

/** Stands in for the browser's WebSocket. */
class Socket {
  static made: Socket[] = []
  readyState = 0
  sent: Record<string, unknown>[] = []
  onopen: (() => void) | null = null
  onmessage: ((event: { data: string }) => void) | null = null
  onclose: (() => void) | null = null
  readonly url: string
  constructor(url: string) {
    this.url = url
    Socket.made.push(this)
  }
  send(data: string): void {
    this.sent.push(JSON.parse(data) as Record<string, unknown>)
  }
  close(): void {
    this.readyState = 3
  }
  open(): void {
    this.readyState = 1
    this.onopen?.()
  }
  say(msg: object): void {
    this.onmessage?.({ data: JSON.stringify(msg) })
  }
  fail(): void {
    this.readyState = 3
    this.onclose?.()
  }
}

describe('Binance live', () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: (MONDAY + 30) * 1000 })
    Socket.made = []
    vi.stubGlobal('WebSocket', Socket)
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  function setup() {
    const heard: unknown[][] = []
    const note =
      (name: string) =>
      (...args: unknown[]) =>
        void heard.push([name, ...args])
    const events: FeedEvents = {
      bar: note('bar'),
      trade: note('trade'),
      quote: note('quote'),
      state: note('state'),
      ready: note('ready'),
      reconnected: note('reconnected'),
      missed: note('missed'),
      refused: note('refused'),
    }
    const feed = new Binance(new ChunkStore())
    feed.start(events)
    const want = (bars: string[], quotes: string[] = []) => feed.want({ bars: new Map(bars.map((n) => [n, new Set(['1m'] as const)])), quotes: new Set(quotes) })
    const only = (name: string) => heard.filter((h) => h[0] === name).map((h) => h.slice(1))
    return { feed, heard, want, only }
  }
  const trade = (s: string, a: number, p: string, q: string, at = MONDAY + 30.5) => ({ e: 'aggTrade', E: at * 1000 + 3, s, a, p, q, f: a * 2, l: a * 2 + 1, T: at * 1000, m: false })

  it('asks for trades and prices in one message and starts a chart when Binance confirms', async () => {
    const s = setup()
    s.want(['ETHUSDT'], ['ETHUSDT', 'SOLUSDT'])
    const socket = Socket.made[0]!
    expect(socket.url).toBe(WS[0])
    socket.open()
    expect(socket.sent).toEqual([{ method: 'SUBSCRIBE', params: ['btcusdt@miniTicker', 'ethusdt@aggTrade', 'ethusdt@miniTicker', 'solusdt@miniTicker'], id: 1 }])
    expect(s.only('ready')).toEqual([])
    socket.say({ result: null, id: 1 })
    expect(s.only('ready')).toEqual([['ETHUSDT']])
  })

  it('passes on every trade once, and says when some were lost', () => {
    const s = setup()
    s.want(['ETHUSDT'])
    const socket = Socket.made[0]!
    socket.open()
    socket.say(trade('ETHUSDT', 100, '2000.50', '0.25'))
    socket.say(trade('ETHUSDT', 100, '2000.50', '0.25'))
    socket.say(trade('ETHUSDT', 101, '2001.00', '1'))
    expect(s.only('trade')).toEqual([
      ['ETHUSDT', MONDAY + 30.5, 2000.5, 0.25],
      ['ETHUSDT', MONDAY + 30.5, 2001, 1],
    ])
    expect(s.only('missed')).toEqual([])
    socket.say(trade('ETHUSDT', 104, '2002', '1'))
    expect(s.only('missed')).toEqual([['ETHUSDT']])
    socket.say({ e: 'aggTrade', s: 'ETHUSDT', a: 105, p: 'x', q: '1', T: 1 })
    expect(s.only('trade').length).toBe(3)
  })

  it('moves a price in the list once a second, and with every trade while the symbol has a chart', () => {
    const s = setup()
    s.want(['ETHUSDT'], ['ETHUSDT', 'BTCUSDT'])
    const socket = Socket.made[0]!
    socket.open()
    socket.say(trade('ETHUSDT', 1, '2000', '1'))
    // Nobody knows the price of a day ago yet.
    expect(s.only('quote')).toEqual([])
    socket.say({ e: '24hrMiniTicker', E: 1, s: 'ETHUSDT', c: '2001.5', o: '1900', h: '2100', l: '1890', v: '10', q: '20000' })
    socket.say({ e: '24hrMiniTicker', E: 1, s: 'BTCUSDT', c: '43000', o: '0', h: '1', l: '1', v: '1', q: '1' })
    socket.say(trade('ETHUSDT', 2, '2003', '1'))
    expect(s.only('quote')).toEqual([
      ['ETHUSDT', 2001.5, 1900],
      ['BTCUSDT', 43000, null],
      ['ETHUSDT', 2003, 1900],
    ])
  })

  it('drops what is no longer wanted, and keeps the stream that shows the connection is alive', async () => {
    const s = setup()
    s.want(['ETHUSDT'], ['BTCUSDT'])
    const socket = Socket.made[0]!
    socket.open()
    s.want([], ['SOLUSDT'])
    // One message every 300 ms.
    await vi.advanceTimersByTimeAsync(700)
    expect(socket.sent.slice(1)).toEqual([
      { method: 'SUBSCRIBE', params: ['solusdt@miniTicker'], id: 2 },
      { method: 'UNSUBSCRIBE', params: ['ethusdt@aggTrade'], id: 3 },
    ])
  })

  it('never sends more than a few messages a second', async () => {
    const s = setup()
    s.want(Array.from({ length: 250 }, (_, i) => `A${i}USDT`))
    const socket = Socket.made[0]!
    socket.open()
    expect(socket.sent.length).toBe(1)
    await vi.advanceTimersByTimeAsync(250)
    expect(socket.sent.length).toBe(1)
    await vi.advanceTimersByTimeAsync(1000)
    expect(socket.sent.map((m) => (m['params'] as string[]).length)).toEqual([100, 100, 51])
  })

  it('tells of a symbol that Binance does not list, which its stream takes without a word', async () => {
    binance()
    const s = setup()
    s.want(['NOPEUSDT', 'XUSDT'])
    const socket = Socket.made[0]!
    socket.open()
    socket.say({ result: null, id: 1 })
    await expect(s.feed.recent('NOPEUSDT', '1m', 10)).rejects.toMatchObject({ status: 404 })
    expect(s.only('refused')).toEqual([['NOPEUSDT', 'Binance does not list NOPEUSDT.']])
    await vi.advanceTimersByTimeAsync(400)
    expect(socket.sent[1]).toEqual({ method: 'UNSUBSCRIBE', params: ['nopeusdt@aggTrade'], id: 2 })
    expect((await s.feed.recent('XUSDT', '1m', 10)).length).toBe(10)
  })

  it('tries the other address after one that never opened, and asks for everything again', async () => {
    const s = setup()
    s.want(['ETHUSDT'])
    Socket.made[0]!.fail()
    await vi.advanceTimersByTimeAsync(1100)
    const second = Socket.made[1]!
    expect(second.url).toBe(WS[1])
    second.open()
    second.say({ result: null, id: 1 })
    second.say(trade('ETHUSDT', 7, '2000', '1'))
    // A connection that was up comes back at the same address.
    await vi.advanceTimersByTimeAsync(20000)
    second.fail()
    await vi.advanceTimersByTimeAsync(1100)
    const third = Socket.made[2]!
    expect(third.url).toBe(WS[1])
    third.open()
    expect(third.sent.map((m) => m['params'])).toEqual([['btcusdt@miniTicker', 'ethusdt@aggTrade']])
    expect(s.only('reconnected').length).toBe(1)
    // Trade ids begin anew for the listener: the gap is the engine's to fill.
    third.say(trade('ETHUSDT', 50, '2000', '1'))
    expect(s.only('missed')).toEqual([])
  })

  it('asks for candles again as soon as the stream is back, not a minute after the network was lost', async () => {
    const asked = binance({ up: [] })
    const s = setup()
    await expect(s.feed.recent('XUSDT', '1m', 10)).rejects.toMatchObject({ status: 502 })
    binance()
    await expect(s.feed.recent('XUSDT', '1m', 10)).rejects.toMatchObject({ status: 502 })
    expect(asked.length).toBe(2)
    s.want(['XUSDT'])
    Socket.made[0]!.open()
    expect((await s.feed.recent('XUSDT', '1m', 10)).length).toBe(10)
  })
})
