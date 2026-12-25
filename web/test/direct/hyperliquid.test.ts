import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ChunkStore } from '../../src/direct/chunks'
import { Engine } from '../../src/direct/engine'
import type { FeedEvents } from '../../src/direct/feed'
import { Hyperliquid, readCandle, readMarkets, REST, WS } from '../../src/direct/hyperliquid'
import { bucketStart } from '../../src/lib/timeframe'
import type { BarTuple } from '../../src/lib/types'

const MONDAY = 1_704_067_200
const DAY = 86400
const HOUR = 3600
const SIZES: Record<string, number> = { '1m': 60, '5m': 300, '15m': 900, '30m': 1800, '1h': HOUR, '2h': 7200, '4h': 14400, '1d': DAY }

const market = (name: string, szDecimals = 2, more: object = {}) => ({ name, szDecimals, maxLeverage: 10, ...more })
const day = (markPx: string, dayBaseVlm: string, dayNtlVlm: string) => ({ markPx, dayBaseVlm, dayNtlVlm, prevDayPx: markPx, midPx: markPx })
const MARKETS = [
  {
    universe: [
      market('xyz:X', 3),
      market('xyz:GOLD', 4),
      market('xyz:CL', 3),
      market('xyz:JPY', 2),
      market('xyz:SP500', 3),
      market('xyz:OLD', 2, { isDelisted: true }),
      market('xyz:OPENAI', 3),
      market('xyz:NEW', 1),
      market('flx:TSLA', 2),
      market('xyz:odd name', 2),
    ],
  },
  [
    day('392.59', '13842.6', '5400000'),
    day('3641.1', '4297.1', '15600000'),
    day('80.632', '192912.9', '15500000'),
    day('161.76', '10324.17', '1670000'),
    day('7417.5', '24492.2', '181000000'),
    day('20.0', '0.0', '0.0'),
    day('1614.1', '', '2900000'),
    day('0.99719', '5', '5'),
    day('400', '1', '400'),
    day('1', '1', '1'),
  ],
]
const NOTES = [
  ['xyz:X', { category: 'stocks', keywords: ['tesla', 'ev'] }],
  ['xyz:GOLD', { category: 'commodities', keywords: ['xau', 'bullion'] }],
  ['xyz:CL', { category: 'commodities', displayName: 'WTIOIL', keywords: ['crude', 'cl'] }],
  ['xyz:JPY', { category: 'fx', displayName: 'USDJPY', keywords: ['yen', 'currency'] }],
  ['xyz:SP500', { category: 'indices', displayName: 'S&P500', keywords: ['spx', 'es'] }],
  ['xyz:OPENAI', { category: 'preipo', keywords: ['oai', 'chatgpt'] }],
  ['flx:TSLA', { category: 'stocks' }],
  'nonsense',
]

interface Question {
  type: string
  dex?: string
  req?: { coin: string; interval: string; startTime: number; endTime: number }
}

interface Fake {
  /** Whether the interval that opens at `t` saw a trade. */
  traded?: (t: number, size: number) => boolean
  /** Hyperliquid has no candle that opens before this time. */
  since?: number
  /** No trade from this time on. */
  until?: number
}

/**
 * Answers like Hyperliquid: a candle for every interval from the first trade it still has to the last, flat
 * where nothing traded, oldest first, and of what was asked for the newest 5000. A name it does not know
 * gets the answer of a server that broke.
 */
function hyperliquid(fake: Fake = {}) {
  const asked: Question[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      const q = JSON.parse(String(init?.body)) as Question
      asked.push(q)
      if (input !== REST || init?.method !== 'POST') return new Response('null', { status: 404 })
      if (q.type === 'metaAndAssetCtxs' && q.dex === 'xyz') return Response.json(MARKETS)
      if (q.type === 'perpConciseAnnotations') return Response.json(NOTES)
      const size = SIZES[q.req?.interval ?? '']
      if (q.type !== 'candleSnapshot' || !q.req || q.req.coin !== 'xyz:X' || !size) return new Response('null', { status: 500 })
      const { traded = () => true, since = 0, until = Infinity } = fake
      let first = Math.ceil(since / size) * size
      let last = Math.floor(Math.min(Date.now() / 1000, until - 1) / size) * size
      while (first <= last && !traded(first, size)) first += size
      while (last >= first && !traded(last, size)) last -= size
      const rows: unknown[] = []
      const from = Math.max(first, Math.ceil(q.req.startTime / 1000 / size) * size)
      for (let t = Math.min(last, Math.floor(q.req.endTime / 1000 / size) * size); t >= from && rows.length < 5000; t -= size)
        rows.unshift(
          traded(t, size)
            ? { t: t * 1000, T: (t + size) * 1000 - 1, s: 'xyz:X', i: q.req.interval, o: '10', c: '11', h: '12', l: '9', v: '1.5', n: 3 }
            : { t: t * 1000, T: (t + size) * 1000 - 1, s: 'xyz:X', i: q.req.interval, o: '11', c: '11', h: '11', l: '11', v: '0.0', n: 0 },
        )
      return Response.json(rows)
    }),
  )
  return asked
}

const candles = (asked: readonly Question[]) => asked.filter((q) => q.type === 'candleSnapshot').map((q) => q.req!)
const rowsOf = (req: { interval: string; startTime: number; endTime: number }) => (req.endTime + 1 - req.startTime) / 1000 / SIZES[req.interval]!

describe('what Hyperliquid sends', () => {
  it('is read as a bar, and a candle without trades as none', () => {
    expect(readCandle({ t: 60000, T: 119999, s: 'xyz:X', i: '1m', o: '2', c: '3', h: '4', l: '1', v: '5.5', n: 7 })).toEqual([60, 2, 4, 1, 3, 5.5])
    expect(readCandle({ t: 120000, T: 179999, s: 'xyz:X', i: '1m', o: '3', c: '3', h: '3', l: '3', v: '0.0', n: 0 })).toBeNull()
    expect(readCandle({ t: 180000, o: '3', c: '3', h: '2', l: '3', v: '1', n: 1 })).toBeNull()
    expect(readCandle('nonsense')).toBeNull()
  })

  it('becomes a list of contracts, each said to be one, the busiest first', () => {
    const { names, symbols } = readMarkets(MARKETS, NOTES)
    expect(symbols.map((s) => [s.id, s.base, s.quote, s.name, s.kind, s.tick, s.volume])).toEqual([
      ['hyperliquid:SP500', 'SP500', 'USD', 'Index contract · spx, es', 'index', 0.1, 24492.2],
      ['hyperliquid:GOLD', 'GOLD', 'USD', 'Commodity contract · xau, bullion', 'commodity', 0.1, 4297.1],
      ['hyperliquid:CL', 'WTIOIL', 'USD', 'Commodity contract · crude, cl', 'commodity', 0.001, 192912.9],
      ['hyperliquid:X', 'X', 'USD', 'Stock contract · tesla, ev', 'stock', 0.01, 13842.6],
      ['hyperliquid:OPENAI', 'OPENAI', 'USD', 'Pre-IPO contract · oai, chatgpt', 'stock', 0.1, undefined],
      // The pair as it is quoted: yen for a dollar.
      ['hyperliquid:JPY', 'USD', 'JPY', 'Currency contract · yen', 'forex', 0.01, 10324.17],
      // Nothing says what it follows.
      ['hyperliquid:NEW', 'NEW', 'USD', 'Contract', 'stock', 0.00001, 5],
    ])
    // A market that no longer trades is still a name Hyperliquid knows. One of another group is not asked about.
    expect([...names].sort()).toEqual(['CL', 'GOLD', 'JPY', 'NEW', 'OLD', 'OPENAI', 'SP500', 'X'])
    expect(() => readMarkets({}, NOTES)).toThrow()
    expect(readMarkets(MARKETS, null).symbols.every((s) => s.name === 'Contract')).toBe(true)
  })
})

describe('Hyperliquid history', () => {
  const NOW = MONDAY + 100 * DAY + 1234
  beforeEach(() => void vi.useFakeTimers({ now: NOW * 1000, shouldAdvanceTime: true }))
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  async function pageAll(engine: Engine, tf: string, limit: number) {
    const all: BarTuple[] = []
    let before: number | null = null
    for (let i = 0; i < 60; i++) {
      const page = await engine.candles('hyperliquid:X', tf, before, limit)
      expect(page.bars.length > 0 || !page.more).toBe(true)
      all.unshift(...page.bars)
      if (!page.more) return all
      before = page.bars[0]![0]
    }
    throw new Error('never ended')
  }
  const engineOf = (store = new ChunkStore()) => new Engine([new Hyperliquid(store)])
  const whole = (bars: BarTuple[], size: number) => bars.every((b, i) => i === 0 || b[0] === bars[i - 1]![0] + size)

  it('shows a chart with one request for candles', async () => {
    const asked = hyperliquid()
    const page = await engineOf().candles('hyperliquid:X', '1m', null, 500)
    expect(page.bars.length).toBe(500)
    expect(page.bars[499]![0]).toBe(bucketStart(NOW, '1m'))
    expect(page.more).toBe(true)
    expect(candles(asked).map((r) => [r.coin, r.interval])).toEqual([['xyz:X', '1m']])
  })

  it('pages back to the first candle Hyperliquid still has, without holes or repeats', async () => {
    const since = MONDAY + 97 * DAY + 5 * HOUR
    const asked = hyperliquid({ since })
    const bars = await pageAll(engineOf(), '1m', 500)
    expect(bars[0]![0]).toBe(since)
    expect(bars[bars.length - 1]![0]).toBe(bucketStart(NOW, '1m'))
    expect(whole(bars, 60)).toBe(true)
    // About 4000 bars, in pages of 500.
    expect(candles(asked).length).toBeLessThan(11)
  })

  it('never asks for more than Hyperliquid answers in one go', async () => {
    const asked = hyperliquid({ since: MONDAY + 40 * DAY })
    const engine = engineOf()
    expect((await engine.candles('hyperliquid:X', '1W', null, 1000)).more).toBe(false)
    await pageAll(engine, '15m', 1500)
    expect(Math.max(...candles(asked).map(rowsOf))).toBeLessThan(5000)
    expect(candles(asked).every((r) => r.startTime % (SIZES[r.interval]! * 1000) === 0 && (r.endTime + 1) % (SIZES[r.interval]! * 1000) === 0)).toBe(true)
  })

  it('leaves out the intervals without trades, and does not take a quiet spell for the end', async () => {
    const quietFrom = MONDAY + 96 * DAY
    const quietTo = MONDAY + 99 * DAY + 20 * HOUR
    hyperliquid({ since: MONDAY + 95 * DAY, traded: (t) => t < quietFrom || t >= quietTo })
    const bars = await pageAll(engineOf(), '1m', 400)
    expect(bars[0]![0]).toBe(MONDAY + 95 * DAY)
    expect(bars.some((b) => b[0] >= quietFrom && b[0] < quietTo)).toBe(false)
    expect(bars.filter((b) => b[0] < quietFrom).length).toBe(1440)
  })

  it('finds the bars of a market whose last trade was days ago', async () => {
    const until = NOW - 2 * DAY
    const asked = hyperliquid({ until })
    const engine = engineOf()
    const page = await engine.candles('hyperliquid:X', '1m', null, 500)
    expect(page.bars.length).toBe(500)
    expect(page.bars[499]![0]).toBe(bucketStart(until - 1, '1m'))
    expect(page.more).toBe(true)
    expect(candles(asked).length).toBe(2)
    // The silence is known from then on, and only what came since is asked for.
    await vi.advanceTimersByTimeAsync(5 * 60 * 1000)
    expect((await engine.candles('hyperliquid:X', '1m', null, 500)).bars.length).toBe(500)
    expect(candles(asked).length).toBe(3)
    expect(rowsOf(candles(asked)[2]!)).toBeLessThan(10)
  })

  it('says that a market never traded, after a look far enough back', async () => {
    const asked = hyperliquid({ until: 0 })
    const page = await engineOf().candles('hyperliquid:X', '1h', null, 500)
    expect([page.bars, page.more]).toEqual([[], false])
    expect(candles(asked).length).toBe(5)
  })

  it('asks once for what is over and only for the newest after that', async () => {
    const asked = hyperliquid({ since: MONDAY + 98 * DAY })
    const engine = engineOf()
    const first = await pageAll(engine, '5m', 300)
    const before = candles(asked).length
    await vi.advanceTimersByTimeAsync(3000)
    expect(await pageAll(engine, '5m', 300)).toEqual(first)
    expect(candles(asked).length).toBe(before + 1)
    expect(rowsOf(candles(asked)[before]!)).toBeLessThan(5)
  })

  it('keeps the bars that Hyperliquid has dropped since, as long as they join what it still has', async () => {
    const store = new ChunkStore()
    const since = MONDAY + 97 * DAY
    hyperliquid({ since })
    expect((await pageAll(engineOf(store), '1m', 1000))[0]![0]).toBe(since)
    // A day later it only has the last three days again.
    await vi.advanceTimersByTimeAsync(DAY * 1000)
    hyperliquid({ since: since + DAY })
    const later = await pageAll(engineOf(store), '1m', 1000)
    expect(later[0]![0]).toBe(since)
    expect(whole(later, 60)).toBe(true)
    expect(later[later.length - 1]![0]).toBe(bucketStart(NOW + DAY, '1m'))
    // After a week away, what lies between is lost. The old bars must not be drawn as if nothing traded since.
    await vi.advanceTimersByTimeAsync(7 * DAY * 1000)
    hyperliquid({ since: since + 8 * DAY })
    const afterAWeek = await pageAll(engineOf(store), '1m', 1000)
    expect(afterAWeek[0]![0]).toBe(since + 8 * DAY)
    expect(whole(afterAWeek, 60)).toBe(true)
  })

  it('tells an unknown symbol at once, though Hyperliquid answers it like a server that broke', async () => {
    const asked = hyperliquid()
    const engine = engineOf()
    const started = Date.now()
    await expect(engine.candles('hyperliquid:NOPE', '1h', null, 10)).rejects.toMatchObject({ status: 404, message: 'Hyperliquid does not list this symbol.' })
    expect(Date.now() - started).toBeLessThan(1000)
    const before = asked.length
    await expect(engine.candles('hyperliquid:NOPE', '1m', null, 10)).rejects.toMatchObject({ status: 404 })
    expect(asked.length).toBe(before)
    expect((await engine.candles('hyperliquid:X', '1h', null, 10)).bars.length).toBe(10)
  })
})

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

describe('Hyperliquid live', () => {
  const NOW = MONDAY + 30
  beforeEach(() => {
    vi.useFakeTimers({ now: NOW * 1000 })
    Socket.made = []
    vi.stubGlobal('WebSocket', Socket)
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  function setup() {
    const asked = hyperliquid()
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
    const feed = new Hyperliquid(new ChunkStore())
    feed.start(events)
    const want = (bars: string[], quotes: string[] = []) => feed.want({ bars: new Map(bars.map((n) => [n, new Set(['1m'] as const)])), quotes: new Set(quotes) })
    const only = (name: string) => heard.filter((h) => h[0] === name).map((h) => h.slice(1))
    /** Opens the connection and lets the requests leave, one every 40 ms. */
    const open = async () => {
      const socket = Socket.made[Socket.made.length - 1]!
      socket.open()
      await vi.advanceTimersByTimeAsync(1000)
      return socket
    }
    return { feed, asked, heard, want, only, open }
  }
  const sub = (type: string, coin: string, more: object = {}) => ({ method: 'subscribe', subscription: { type, coin, ...more } })
  const candle = (coin: string, t: number, c: string, v: string, n = 2) => ({ channel: 'candle', data: { t: t * 1000, T: (t + 60) * 1000 - 1, s: coin, i: '1m', o: '10', c, h: '12', l: '9', v, n } })
  const subscribing = (socket: Socket) => socket.sent.filter((m) => m['method'] !== 'ping')

  it('says on every chart that the price is a contract’s', () => {
    hyperliquid()
    const got: object[] = []
    const sink = (m: object) => void got.push(m)
    const engine = new Engine([new Hyperliquid(new ChunkStore())])
    engine.subscribe(sink, 'hyperliquid:X', '1h')
    expect(got[0]).toEqual({ type: 'notice', symbol: 'hyperliquid:X', message: 'Contract price, not the market’s own' })
    engine.unsubscribe(sink, 'hyperliquid:X', '1h')
  })

  it('asks for the candles of a chart first, then for the last trade and the day of every price', async () => {
    const s = setup()
    s.want(['X'], ['X', 'GOLD'])
    const socket = await s.open()
    expect(socket.url).toBe(WS)
    expect(subscribing(socket)).toEqual([
      sub('candle', 'xyz:X', { interval: '1m' }),
      sub('trades', 'xyz:X'),
      sub('activeAssetCtx', 'xyz:X'),
      sub('trades', 'xyz:GOLD'),
      sub('activeAssetCtx', 'xyz:GOLD'),
    ])
    // Hyperliquid sends no candle until the next trade, so the chart is told to fetch the bars up to now.
    expect(s.only('ready')).toEqual([])
    socket.say({ channel: 'subscriptionResponse', data: sub('trades', 'xyz:X') })
    socket.say({ channel: 'subscriptionResponse', data: sub('candle', 'xyz:X', { interval: '1m' }) })
    expect(s.only('ready')).toEqual([['X']])
  })

  it('never asks for a name that Hyperliquid does not know, which would cost the connection', async () => {
    const s = setup()
    s.want(['NOPE', 'X'], ['flx:TSLA', 'OLD'])
    const socket = await s.open()
    expect(subscribing(socket)).toEqual([sub('candle', 'xyz:X', { interval: '1m' }), sub('trades', 'xyz:OLD'), sub('activeAssetCtx', 'xyz:OLD')])
    expect(s.only('refused')).toEqual([
      ['NOPE', 'Hyperliquid does not list NOPE.'],
      ['flx:TSLA', 'Hyperliquid does not list flx:TSLA.'],
    ])
    // Said once, not with every change of what is wanted.
    s.want(['NOPE', 'X'])
    await vi.advanceTimersByTimeAsync(1000)
    expect(s.only('refused').length).toBe(2)
  })

  it('waits for the names when they cannot be had, and asks again', async () => {
    const s = setup()
    vi.stubGlobal('fetch', vi.fn(async () => new Response('null', { status: 500 })))
    s.want(['X'])
    const socket = await s.open()
    // Hyperliquid answers every ping, so the connection is not taken for dead meanwhile.
    const wait = async (seconds: number) => {
      for (let i = 0; i < seconds; i += 5) {
        await vi.advanceTimersByTimeAsync(5000)
        socket.say({ channel: 'pong' })
      }
    }
    await wait(20)
    expect(subscribing(socket)).toEqual([])
    hyperliquid()
    await wait(20)
    expect(subscribing(socket)).toEqual([sub('candle', 'xyz:X', { interval: '1m' })])
  })

  it('passes on every candle as the bar it is', async () => {
    const s = setup()
    s.want(['X'])
    const socket = await s.open()
    socket.say(candle('xyz:X', MONDAY, '11', '0.5'))
    socket.say(candle('xyz:X', MONDAY, '11.5', '0.75', 3))
    // Not a market of this chart, not a candle with trades, not a candle.
    socket.say(candle('xyz:GOLD', MONDAY, '11', '0.5'))
    socket.say(candle('xyz:X', MONDAY + 60, '11', '0.0', 0))
    socket.say({ channel: 'candle', data: 'nonsense' })
    socket.say({ channel: 'error', data: 'Already subscribed: {"type":"candle","interval":"1m","coin":"xyz:X"}' })
    expect(s.only('bar')).toEqual([
      ['X', '1m', [MONDAY, 10, 12, 9, 11, 0.5]],
      ['X', '1m', [MONDAY, 10, 12, 9, 11.5, 0.75]],
    ])
  })

  it('takes the last trade as the price, and the price of a day ago from the figures of the day', async () => {
    const s = setup()
    s.want([], ['X'])
    const socket = await s.open()
    const trade = (px: string, time: number) => ({ coin: 'xyz:X', side: 'B', px, sz: '0.5', time, hash: '0x1', tid: 7 })
    // The first message holds the trades made before.
    socket.say({ channel: 'trades', data: [trade('390.1', 1000), trade('392.5', 3000), trade('391', 2000)] })
    expect(s.only('quote')).toEqual([['X', 392.5, null]])
    const figures = (prevDayPx: string) => ({ channel: 'activeAssetCtx', data: { coin: 'xyz:X', ctx: { prevDayPx, markPx: '1', midPx: '2', oraclePx: '3' } } })
    // Once a second, whether or not anything changed.
    for (let i = 0; i < 5; i++) socket.say(figures('395.91'))
    socket.say({ channel: 'trades', data: [trade('392.6', 4000)] })
    socket.say({ channel: 'trades', data: [] })
    socket.say(figures('396'))
    expect(s.only('quote').slice(1)).toEqual([
      ['X', 392.5, 395.91],
      ['X', 392.6, 395.91],
      ['X', 392.6, 396],
    ])
  })

  it('drops what is no longer wanted', async () => {
    const s = setup()
    s.want(['X'], ['GOLD'])
    const socket = await s.open()
    socket.say({ channel: 'trades', data: [{ coin: 'xyz:GOLD', px: '3641.1', time: 1 }] })
    s.want([], ['X'])
    await vi.advanceTimersByTimeAsync(1000)
    const unsub = (type: string, coin: string, more: object = {}) => ({ ...sub(type, coin, more), method: 'unsubscribe' })
    expect(subscribing(socket).slice(3)).toEqual([
      sub('trades', 'xyz:X'),
      sub('activeAssetCtx', 'xyz:X'),
      unsub('candle', 'xyz:X', { interval: '1m' }),
      unsub('trades', 'xyz:GOLD'),
      unsub('activeAssetCtx', 'xyz:GOLD'),
    ])
    // What still arrives for them is not passed on.
    socket.say(candle('xyz:X', MONDAY, '11', '0.5'))
    socket.say({ channel: 'trades', data: [{ coin: 'xyz:GOLD', px: '3650', time: 2 }] })
    expect([s.only('bar'), s.only('quote').length]).toEqual([[], 1])
  })

  it('keeps a quiet connection alive, and never sends faster than Hyperliquid allows', async () => {
    const s = setup()
    s.want(['X'], ['X', 'GOLD', 'CL', 'JPY', 'SP500', 'OPENAI', 'NEW', 'OLD'])
    const socket = Socket.made[0]!
    socket.open()
    await vi.advanceTimersByTimeAsync(100)
    expect(socket.sent.length).toBeLessThan(5)
    await vi.advanceTimersByTimeAsync(900)
    expect(socket.sent.length).toBe(17)
    await vi.advanceTimersByTimeAsync(10000)
    expect(socket.sent.slice(17)).toEqual([{ method: 'ping' }, { method: 'ping' }])
    // Nobody wants anything any more.
    s.want([])
    await vi.advanceTimersByTimeAsync(20000)
    expect(socket.sent.filter((m) => m['method'] === 'ping').length).toBe(2)
  })

  it('asks for everything again on a new connection, and for the names when the last one ended at once', async () => {
    const s = setup()
    s.want(['X'])
    const first = await s.open()
    const lists = () => s.asked.filter((q) => q.type === 'metaAndAssetCtxs').length
    expect(lists()).toBe(1)
    await vi.advanceTimersByTimeAsync(20000)
    first.fail()
    await vi.advanceTimersByTimeAsync(1100)
    const second = await s.open()
    expect(subscribing(second)).toEqual([sub('candle', 'xyz:X', { interval: '1m' })])
    expect(s.only('reconnected').length).toBe(1)
    expect(lists()).toBe(1)
    // A connection that ends right after the requests was most likely closed for one of the names.
    second.fail()
    await vi.advanceTimersByTimeAsync(2100)
    await s.open()
    expect(lists()).toBe(2)
  })

  it('gives a chart the newest state, whether the stream or the answer has it', async () => {
    const s = setup()
    s.want(['X'])
    const socket = await s.open()
    const newest = bucketStart(Date.now() / 1000, '1m')
    // The answer holds a volume of 1.5 for every bar.
    socket.say(candle('xyz:X', newest, '11.5', '2.5', 4))
    expect((await s.feed.recent('X', '1m', 3)).map((b) => [b[0], b[4], b[5]])).toEqual([
      [newest - 120, 11, 1.5],
      [newest - 60, 11, 1.5],
      [newest, 11.5, 2.5],
    ])
    // The next bar began before the answer was asked for again: the last state of the one before still counts.
    socket.say(candle('xyz:X', newest + 60, '12', '0.25', 1))
    expect((await s.feed.recent('X', '1m', 2)).map((b) => [b[0], b[4], b[5]])).toEqual([
      [newest, 11.5, 2.5],
      [newest + 60, 12, 0.25],
    ])
  })
})
