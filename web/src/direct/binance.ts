import { bucketStart, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, SymbolInfo } from '../lib/types'
import { volumeOf } from './catalog'
import type { ChunkStore } from './chunks'
import { DirectError } from './errors'
import type { Feed, FeedEvents, HistoryPage, Wanted } from './feed'
import { getJson, Limiter, orElse, type Verdict } from './http'
import { nameOf } from './names'
import { orderBars, tidy } from './timeframes'
import { Upstream } from './upstream'

/**
 * Binance keeps addresses that hand out prices and nothing else. They come first: the main ones refuse
 * some countries, the United States among them.
 */
export const REST = ['https://data-api.binance.vision', 'https://api.binance.com']
export const WS = ['wss://data-stream.binance.vision/ws', 'wss://stream.binance.com:9443/ws']
/** The most candles one request returns, and so the size of a stored block. */
const BLOCK = 1000
/** Blocks fetched for one page. A longer request comes back short with more to follow. */
const MAX_BLOCKS = 4
/** A candle is final when it closes. This only allows for clocks that differ. */
const SETTLE_S = 10
const TAIL_TTL_MS = 1500
const PING_MS = 4000
/** After no address answered, nobody waits for another try this long. */
const AWAY_MS = 60000
/** How long the list of symbols waits for the volumes. */
const EXTRA_MS = 4000
/** Binance closes a connection that sends more than five messages a second. */
const GAP_MS = 300
/** Streams per message, far below what one message may hold. */
const BATCH = 100
/** Always subscribed to, so that a healthy connection is never silent. */
const PULSE = 'btcusdt@miniTicker'
const NATIVE: readonly Timeframe[] = ['1m', '5m', '15m', '30m', '1h', '2h', '4h', '1D']
const FIAT = new Set(['USD', 'EUR', 'GBP', 'JPY', 'CHF', 'CAD', 'AUD', 'AED', 'NZD'])
const UNREACHABLE = 'Binance could not be reached from here. It does not serve some countries, the United States among them.'
/** What Binance calls its markets. Anything else would be refused as a badly written request, which says less. */
const SYMBOL = /^[A-Z0-9]{2,32}$/
/** How long the list of every name counts as complete. */
const NAMES_TTL_MS = 10 * 60 * 1000
const unlisted = () => new DirectError(404, 'Binance does not list this symbol.')

const now = () => Math.floor(Date.now() / 1000)
const num = (x: unknown): number => (typeof x === 'string' || typeof x === 'number' ? Number(x) : NaN)
const interval = (tf: Timeframe): string => tf.toLowerCase()
const isMap = (b: unknown): Verdict => (typeof b === 'object' && b !== null && !Array.isArray(b) ? 'ok' : 'bad')
const isList = (b: unknown): Verdict => (Array.isArray(b) ? 'ok' : 'bad')

/**
 * Binance sends `[open time, open, high, low, close, volume, close time, quote volume, trades, …]`, oldest
 * first, times in milliseconds. It makes a flat candle for an interval without trades. Coinbase and the
 * live feed make none, and indicators must not depend on where a bar came from.
 */
export function readKlines(rows: unknown): BarTuple[] {
  if (!Array.isArray(rows)) return []
  return orderBars(
    rows
      .filter((r): r is unknown[] => Array.isArray(r) && r.length >= 9 && num(r[8]) > 0)
      .map((r) => [num(r[0]) / 1000, num(r[1]), num(r[2]), num(r[3]), num(r[4]), tidy(num(r[5]))] as BarTuple),
  )
}

export class Binance implements Feed {
  readonly id = 'binance'
  readonly name = 'Binance'
  readonly notes =
    'Live trades and full history from Binance, the busiest crypto exchange. Prices are from this exchange only. ' +
    'It does not serve some countries.'
  readonly native = NATIVE
  readonly live = 'trades' as const
  // Public limit: 6000 weight a minute per IP address, and a page of candles weighs 2.
  private readonly limits = [new Limiter(10, 10)]
  private readonly store: ChunkStore
  private readonly loading = new Map<string, Promise<BarTuple[]>>()
  private readonly tails = new Map<string, { at: number; bars: Promise<BarTuple[]> }>()
  private base: Promise<string> | undefined
  private names: { at: number; all: Promise<Set<string> | null> } | undefined
  /** Symbols whose candles have come once. */
  private readonly answered = new Set<string>()
  /** Symbols that were not among the names, and when. */
  private readonly absent = new Map<string, number>()
  private awayUntil = 0
  private events: FeedEvents | null = null
  private link: Upstream | undefined
  private socket = 0
  private tried = false
  private wanted: Wanted = { bars: new Map(), quotes: new Set() }
  private readonly sent = new Set<string>()
  private readonly asked = new Map<number, string[]>()
  private nextId = 1
  private outbox: object[] = []
  private draining: ReturnType<typeof setInterval> | undefined
  private readonly refused = new Set<string>()
  private readonly lastTrade = new Map<string, number>()
  private readonly opens = new Map<string, number>()
  private diffing = false

  constructor(store: ChunkStore) {
    this.store = store
  }

  /**
   * The first address that answers. A refused country gets its answer without the header a page needs to
   * read it, so all the page ever sees is a failed request.
   */
  private host(): Promise<string> {
    if (Date.now() < this.awayUntil) return Promise.reject(new DirectError(502, UNREACHABLE))
    return (this.base ??= (async () => {
      const answers = REST.map((host) =>
        fetch(`${host}/api/v3/ping`, {
          cache: 'no-store',
          credentials: 'omit',
          referrerPolicy: 'no-referrer',
          signal: AbortSignal.timeout(PING_MS),
        }).then(
          (res) => res.ok,
          () => false,
        ),
      )
      for (const [i, answer] of answers.entries()) if (await answer) return REST[i]!
      this.base = undefined
      this.awayUntil = Date.now() + AWAY_MS
      throw new DirectError(502, UNREACHABLE)
    })())
  }

  private async get(path: string, judge: (body: unknown) => Verdict, limits = this.limits): Promise<unknown> {
    const host = await this.host()
    try {
      return await getJson(host + path, this.name, limits, judge)
    } catch (error) {
      // The address may have stopped answering: look for one again next time.
      if (error instanceof DirectError && error.status === 502) this.base = undefined
      throw error
    }
  }

  async symbols(): Promise<SymbolInfo[]> {
    const [info, day] = await Promise.all([
      this.get('/api/v3/exchangeInfo?symbolStatus=TRADING&showPermissionSets=false', isMap),
      // How much each market trades. The list is worth having without it, so it neither waits long for this
      // nor lets its retries hold back the candles.
      orElse(this.get('/api/v3/ticker/24hr?type=MINI', isList, [new Limiter(1, 1)]), EXTRA_MS, []),
    ])
    const rows = (info as { symbols?: unknown }).symbols
    if (!Array.isArray(rows)) throw new DirectError(502, 'Binance sent an answer that could not be read.')
    const traded = new Map((day as Record<string, unknown>[]).map((t) => [String(t['symbol']), t['volume']]))
    return (rows as Record<string, unknown>[])
      .filter((p) => p['status'] === 'TRADING' && SYMBOL.test(String(p['symbol'])))
      .map((p) => {
        const base = String(p['baseAsset'])
        const quote = String(p['quoteAsset'])
        const filters = (Array.isArray(p['filters']) ? p['filters'] : []) as Record<string, unknown>[]
        const step = num(filters.find((f) => f['filterType'] === 'PRICE_FILTER')?.['tickSize'])
        return {
          id: `binance:${String(p['symbol'])}`,
          provider: 'binance',
          base,
          quote,
          name: nameOf(base),
          tick: step > 0 ? step : 0.01,
          kind: FIAT.has(base) && FIAT.has(quote) ? 'forex' : 'crypto',
          ...volumeOf(traded.get(String(p['symbol']))),
        }
      })
  }

  /**
   * Whether Binance knows this name, or null when that cannot be found out. Binance refuses an unknown symbol
   * without the header a page needs to read the answer, so to the page it looks like a lost connection. The
   * prices of everything, trading or paused, are the smallest list of every name.
   */
  private listed(native: string): Promise<boolean | null> {
    if (!this.names || Date.now() - this.names.at > NAMES_TTL_MS) {
      const all = this.get('/api/v3/ticker/price', isList, [new Limiter(1, 1)]).then(
        (rows) => new Set((rows as Record<string, unknown>[]).map((r) => String(r['symbol']))),
        () => null,
      )
      const held = (this.names = { at: Date.now(), all })
      void all.then((got) => !got && this.names === held && (this.names = undefined))
    }
    return this.names.all.then((all) => (all ? all.has(native) : null))
  }

  private async klines(native: string, tf: Timeframe, query: Record<string, number>): Promise<BarTuple[]> {
    if (!SYMBOL.test(native) || Date.now() - (this.absent.get(native) ?? -Infinity) < NAMES_TTL_MS) throw unlisted()
    const words = new URLSearchParams({ symbol: native, interval: interval(tf) })
    for (const [name, value] of Object.entries(query)) words.set(name, String(value))
    const path = `/api/v3/klines?${words}`
    if (this.answered.has(native)) return readKlines(await this.get(path, isList))
    // The first time, the names are asked for beside the candles: the tries for a symbol that is not there
    // take seconds to run out. They pause a limiter of their own, so that the other charts do not wait with them.
    const rows = this.get(path, isList, [new Limiter(10, 10), ...this.limits])
    const checked = this.listed(native).then((listed) => {
      if (listed !== false) return rows
      this.absent.set(native, Date.now())
      throw unlisted()
    })
    const bars = readKlines(await Promise.race([rows, checked]))
    this.answered.add(native)
    return bars
  }

  /** One block of candles, complete up to now. A block that is over is asked for once and then kept. */
  private block(native: string, tf: Timeframe, index: number): Promise<BarTuple[]> {
    const size = tfSeconds(tf)
    const from = index * BLOCK * size
    const to = from + BLOCK * size
    const id = `binance:${native}|${tf}|${index}`
    if (to + SETTLE_S > now()) {
      const held = this.tails.get(id)
      if (held && Date.now() - held.at < TAIL_TTL_MS) return held.bars
      const bars = this.klines(native, tf, { startTime: from * 1000, limit: BLOCK })
      this.tails.set(id, { at: Date.now(), bars })
      bars.catch(() => this.tails.delete(id))
      if (this.tails.size > 100) this.tails.delete(this.tails.keys().next().value!)
      return bars
    }
    let job = this.loading.get(id)
    if (!job) {
      job = (async () => {
        const held = await this.store.get(id)
        if (held && held.from === from && held.to === to) return held.bars
        const bars = await this.klines(native, tf, { startTime: from * 1000, endTime: to * 1000 - 1, limit: BLOCK })
        this.store.put(id, { from, to, bars })
        return bars
      })().finally(() => this.loading.delete(id))
      this.loading.set(id, job)
    }
    return job
  }

  async history(native: string, tf: Timeframe, before: number | null, need: number): Promise<HistoryPage> {
    const size = tfSeconds(tf)
    const width = BLOCK * size
    const originKey = `origin:binance:${native}`
    const origin = await this.store.getMeta<number>(originKey)
    const end = Math.min(before ?? Infinity, bucketStart(now(), tf) + size)
    let index = Math.floor((end - 1) / width)
    const blocks = Math.min(MAX_BLOCKS, Math.max(1, Math.ceil((need - (end - index * width) / size) / BLOCK) + 1))
    // The common case needs two blocks, so ask for them together.
    for (let i = 0; i < blocks; i++) {
      if (origin !== undefined && (index - i + 1) * width <= origin) break
      this.block(native, tf, index - i).catch(() => {})
    }
    let bars: BarTuple[] = []
    let from = end
    for (let used = 0; bars.length < need; used++) {
      if (used >= blocks && bars.length > 0) break
      if (origin !== undefined && from <= origin) return { bars, from: 0, end: true }
      const part = (await this.block(native, tf, index)).filter((b) => b[0] < end)
      bars = [...part, ...bars]
      from = index * width
      if (part.length > 0) {
        index--
        continue
      }
      // An empty block is either a quiet spell or the time before the listing. Daily bars tell which.
      const traded = await this.lastDayBefore(native, from)
      if (traded === null) {
        if (bars.length > 0) this.store.putMeta(originKey, bucketStart(bars[0]![0], '1D'))
        return { bars, from: 0, end: true }
      }
      index = Math.min(index - 1, Math.floor((traded + 86400 - 1) / width))
      from = Math.min(from, traded + 86400)
    }
    return { bars, from, end: origin !== undefined && from <= origin }
  }

  /** Open time of the newest day with trades that opens before `t`, or null when there is none. */
  private async lastDayBefore(native: string, t: number): Promise<number | null> {
    if (t <= 0) return null
    const days = await this.klines(native, '1D', { endTime: t * 1000 - 1, limit: BLOCK })
    return days.filter((b) => b[0] < t).pop()?.[0] ?? null
  }

  async recent(native: string, tf: Timeframe, count: number): Promise<BarTuple[]> {
    try {
      return await this.klines(native, tf, { limit: count })
    } catch (error) {
      // The socket takes any name without a word, so this is where an unknown symbol shows.
      if (error instanceof DirectError && error.status === 404 && !this.refused.has(native)) {
        this.refused.add(native)
        this.events?.refused(native, `Binance does not list ${native}.`)
        this.want(this.wanted)
      }
      throw error
    }
  }

  start(events: FeedEvents): void {
    this.events = events
    this.link = new Upstream({
      url: () => this.address(),
      onState: (state) => events.state(state),
      onOpen: (again) => {
        this.tried = false
        // Binance is in reach after all: a short loss of the network must not keep the candles away for a minute.
        this.awayUntil = 0
        this.sent.clear()
        this.asked.clear()
        this.outbox = []
        clearInterval(this.draining)
        this.draining = undefined
        this.lastTrade.clear()
        this.diff()
        if (again) events.reconnected()
      },
      onMessage: (msg) => this.receive(msg),
    })
  }

  /** The address that worked last, or the next one after an attempt that never opened. */
  private address(): string {
    if (this.tried) this.socket = (this.socket + 1) % WS.length
    this.tried = true
    return WS[this.socket]!
  }

  want(wanted: Wanted): void {
    this.wanted = wanted
    this.link?.want(wanted.bars.size + wanted.quotes.size > 0)
    if (this.diffing) return
    this.diffing = true
    // Sixteen charts subscribe in one go; send that as one message.
    setTimeout(() => {
      this.diffing = false
      this.diff()
    }, 20)
  }

  private diff(): void {
    if (!this.link?.live) return
    const goal = new Set([PULSE])
    // One name that Binance cannot read would cost the whole message.
    const asks = (n: string) => SYMBOL.test(n) && !this.refused.has(n)
    // Trades taken by one order at one price come as one message.
    for (const n of this.wanted.bars.keys()) if (asks(n)) goal.add(`${n.toLowerCase()}@aggTrade`)
    for (const n of this.wanted.quotes) if (asks(n)) goal.add(`${n.toLowerCase()}@miniTicker`)
    const add = [...goal].filter((s) => !this.sent.has(s))
    const drop = [...this.sent].filter((s) => !goal.has(s))
    this.ask('SUBSCRIBE', add)
    this.ask('UNSUBSCRIBE', drop)
    for (const s of add) this.sent.add(s)
    for (const s of drop) {
      this.sent.delete(s)
      if (s.endsWith('@aggTrade')) this.lastTrade.delete(s.slice(0, -'@aggTrade'.length).toUpperCase())
      // The opening price moves on while nobody listens.
      else this.opens.delete(s.slice(0, -'@miniTicker'.length).toUpperCase())
    }
  }

  private ask(method: 'SUBSCRIBE' | 'UNSUBSCRIBE', streams: string[]): void {
    for (let i = 0; i < streams.length; i += BATCH) {
      const params = streams.slice(i, i + BATCH)
      const id = this.nextId++
      if (method === 'SUBSCRIBE') this.asked.set(id, params)
      this.say({ method, params, id })
    }
  }

  /** The first message leaves at once, the others one by one. */
  private say(msg: object): void {
    this.outbox.push(msg)
    if (this.draining) return
    const next = () => {
      const due = this.outbox.shift()
      if (due) return this.link?.send(due)
      clearInterval(this.draining)
      this.draining = undefined
    }
    next()
    this.draining = setInterval(next, GAP_MS)
  }

  private receive(msg: Record<string, unknown>): void {
    const events = this.events
    if (!events) return
    if (typeof msg['id'] === 'number') {
      const streams = this.asked.get(msg['id']) ?? []
      this.asked.delete(msg['id'])
      // `result: null` confirms a request: trades flow from now on.
      if ('result' in msg)
        for (const s of streams) if (s.endsWith('@aggTrade')) events.ready(s.slice(0, -'@aggTrade'.length).toUpperCase())
      return
    }
    const native = msg['s']
    if (typeof native !== 'string') return
    if (msg['e'] === 'aggTrade') {
      const id = num(msg['a'])
      const last = this.lastTrade.get(native)
      if (last !== undefined && id <= last) return
      this.lastTrade.set(native, id)
      const price = num(msg['p'])
      const size = num(msg['q'])
      const time = num(msg['T']) / 1000
      if (!(price > 0) || !(size >= 0) || !Number.isFinite(time)) return
      events.trade(native, time, price, size)
      // Ids count up by one per symbol, so a jump means lost trades.
      if (last !== undefined && id > last + 1) events.missed(native)
      // The ticker only speaks once a second. A symbol with a chart moves its row in the list with every trade.
      const open = this.opens.get(native)
      if (open !== undefined) events.quote(native, price, open)
    } else if (msg['e'] === '24hrMiniTicker') {
      const price = num(msg['c'])
      const open = num(msg['o'])
      if (open > 0) this.opens.set(native, open)
      else this.opens.delete(native)
      if (price > 0) events.quote(native, price, open > 0 ? open : null)
    }
  }
}
