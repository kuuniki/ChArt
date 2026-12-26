import { bucketStart, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, SymbolInfo } from '../lib/types'
import { volumeOf } from './catalog'
import { CHUNK_BARS, joinChunks, type ChunkStore } from './chunks'
import { DirectError } from './errors'
import type { Feed, FeedEvents, HistoryPage, Wanted } from './feed'
import { getJson, Limiter, type Verdict } from './http'
import { orderBars, tidy } from './timeframes'
import { Upstream } from './upstream'

export const REST = 'https://api.hyperliquid.xyz/info'
export const WS = 'wss://api.hyperliquid.xyz/ws'
/** The group of markets that follow stocks, indices, metals, oil and currencies. Hyperliquid writes it before every name. */
const GROUP = 'xyz'
const NATIVE: readonly Timeframe[] = ['1m', '5m', '15m', '30m', '1h', '2h', '4h', '1D']
/** Hyperliquid answers with at most 5000 candles, the newest of what was asked for. Staying below that, nothing is cut off. */
const MOST_ROWS = 4000
/** Requests one page of history may cost. A quiet market then comes with fewer bars and is asked again on scrolling. */
const MOST_ASKS = 4
const NEWEST_TTL_MS = 2000
const SETTLE_S = 60
const NAMES_TTL_MS = 60 * 60 * 1000
const NAMES_RETRY_MS = 5000
/** Hyperliquid closes a connection that it has sent nothing to for a minute, and a quiet market sends nothing. */
const PING_MS = 5000
/** Hyperliquid allows 2000 messages a minute. */
const GAP_MS = 40
/** Hyperliquid allows 1000 subscriptions. */
const MOST_STREAMS = 900
/** A connection that ends this soon after it opened was most likely closed for a name Hyperliquid does not know. */
const SOON_MS = 5000
/** What Hyperliquid calls its markets, after the group. */
const NAME = /^[A-Z0-9]{1,24}$/
const KINDS: Record<string, [kind: string, label: string]> = {
  stocks: ['stock', 'Stock contract'],
  preipo: ['stock', 'Pre-IPO contract'],
  indices: ['index', 'Index contract'],
  commodities: ['commodity', 'Commodity contract'],
  fx: ['forex', 'Currency contract'],
}
const unlisted = () => new DirectError(404, 'Hyperliquid does not list this symbol.')
const unreadable = () => new DirectError(502, 'Hyperliquid sent an answer that could not be read.')

const now = () => Math.floor(Date.now() / 1000)
const num = (x: unknown): number => (typeof x === 'string' || typeof x === 'number' ? Number(x) : NaN)
const interval = (tf: Timeframe): string => tf.toLowerCase()
const isList = (b: unknown): Verdict => (Array.isArray(b) ? 'ok' : 'bad')
const coin = (native: string): string => `${GROUP}:${native}`
/** The name without its group, or nothing for a market of another group. */
const nativeOf = (name: unknown): string | null =>
  typeof name === 'string' && name.startsWith(`${GROUP}:`) && NAME.test(name.slice(GROUP.length + 1)) ? name.slice(GROUP.length + 1) : null

type Row = Record<string, unknown>
const isRow = (x: unknown): x is Row => typeof x === 'object' && x !== null && !Array.isArray(x)

/**
 * A candle is `{t, o, h, l, c, v, n}`, with the open time in milliseconds and `n` trades. Hyperliquid fills
 * the time between two trades with flat candles of no trades. Coinbase and the live feed make none, and
 * indicators must not depend on where a bar came from.
 */
export function readCandle(row: unknown): BarTuple | null {
  if (!isRow(row) || !(num(row['n']) > 0)) return null
  const bar: BarTuple = [num(row['t']) / 1000, num(row['o']), num(row['h']), num(row['l']), num(row['c']), tidy(num(row['v']))]
  return orderBars([bar])[0] ?? null
}

export function readCandles(rows: unknown): BarTuple[] {
  if (!Array.isArray(rows)) return []
  return orderBars(rows.map(readCandle).filter((b) => b !== null))
}

/** What there is up to now. */
interface Tail extends Page {
  from: number
  /** It begins where the kept bars end. */
  joined: boolean
}

interface Page {
  bars: BarTuple[]
  /**
   * Where the answer begins, candles without trades counted. Hyperliquid has a candle for every interval
   * from its first to its last trade, so before this time it has nothing, and none at all means nothing here.
   */
  since: number | null
}

/** Prices have five figures that count, and no more decimals than six less those of the size. A whole number always goes. */
function tickOf(price: number, sizeDecimals: number): number {
  const finest = -(6 - (Number.isInteger(sizeDecimals) ? Math.min(6, Math.max(0, sizeDecimals)) : 0))
  const figures = price > 0 ? Math.floor(Math.log10(price)) - 4 : finest
  return Number(`1e${Math.min(0, Math.max(finest, figures))}`)
}

export interface Markets {
  /** Every name Hyperliquid knows, trading or not. */
  names: Set<string>
  /** What trades, the busiest first. */
  symbols: SymbolInfo[]
}

/**
 * `markets` is `[{universe: [{name, szDecimals, isDelisted?}]}, [{markPx, dayBaseVlm, dayNtlVlm}]]`, in the same
 * order. `notes` is `[[name, {category, displayName?, keywords?}]]` and says what a market follows: the
 * names alone do not tell gold from a share.
 */
export function readMarkets(markets: unknown, notes: unknown): Markets {
  const [meta, days] = Array.isArray(markets) ? (markets as unknown[]) : []
  const universe = isRow(meta) ? meta['universe'] : null
  if (!Array.isArray(universe) || !Array.isArray(days)) throw unreadable()
  const about = new Map<string, Row>()
  for (const n of Array.isArray(notes) ? (notes as unknown[]) : [])
    if (Array.isArray(n) && typeof n[0] === 'string' && isRow(n[1])) about.set(n[0], n[1])
  const names = new Set<string>()
  const found: { info: SymbolInfo; turnover: number }[] = []
  universe.forEach((u: unknown, i) => {
    const native = isRow(u) ? nativeOf(u['name']) : null
    if (!isRow(u) || !native) return
    names.add(native)
    if (u['isDelisted'] === true) return
    const day = isRow(days[i]) ? (days[i] as Row) : {}
    const note = about.get(coin(native)) ?? {}
    const [kind, label] = KINDS[String(note['category'])] ?? ['stock', 'Contract']
    // Hyperliquid shows some markets under a clearer name than the one it trades them by.
    const shown = String(note['displayName'] ?? '').toUpperCase().replace(/[^A-Z0-9]/g, '') || native
    const pair = kind === 'forex' && /^[A-Z]{6}$/.test(shown)
    const base = pair ? shown.slice(0, 3) : shown
    const hints = (Array.isArray(note['keywords']) ? (note['keywords'] as unknown[]) : [])
      .map((k) => String(k).toLowerCase())
      .filter((k) => /^[a-z0-9]{1,16}$/.test(k) && !label.toLowerCase().includes(k))
    found.push({
      info: {
        id: `hyperliquid:${native}`,
        provider: 'hyperliquid',
        base,
        quote: pair ? shown.slice(3) : 'USD',
        // The hints are Hyperliquid's own words for the market, and what a search for "tesla" or "nasdaq" finds.
        name: hints.length ? `${label} · ${hints.slice(0, 3).join(', ')}` : label,
        tick: tickOf(num(day['markPx']), num(u['szDecimals'])),
        kind,
        ...volumeOf(day['dayBaseVlm']),
      },
      turnover: num(day['dayNtlVlm']) || 0,
    })
  })
  // An empty search shows the list as it comes.
  found.sort((a, b) => b.turnover - a.turnover)
  return { names, symbols: found.map((f) => f.info) }
}

/** What to subscribe to: `candle|TSLA|1m`, `trades|TSLA` or `day|TSLA`. */
function subscription(stream: string): object {
  const [type, native = '', tf = ''] = stream.split('|')
  if (type === 'candle') return { type, coin: coin(native), interval: interval(tf as Timeframe) }
  return { type: type === 'day' ? 'activeAssetCtx' : 'trades', coin: coin(native) }
}

export class Hyperliquid implements Feed {
  readonly id = 'hyperliquid'
  readonly name = 'Hyperliquid'
  readonly notes =
    'Contracts that follow stocks, indices, gold, oil and currencies, traded day and night. ' +
    'Prices are the contract’s own and can differ from the real market’s, most of all while it is closed. ' +
    'Hyperliquid only hands out about the newest 5,000 bars per timeframe. Older ones are kept on this device as you use it.'
  readonly notice = 'Contract price, not the market’s own'
  readonly native = NATIVE
  readonly live = 'bars' as const
  /**
   * Hyperliquid allows a weight of 1200 a minute per IP address. A request weighs 20, and one more for every
   * 60 candles it returns. One turn of this limiter stands for a weight of ten: 600 at once, then 540 a minute.
   */
  private readonly turns = new Limiter(0.9, 60)
  private readonly store: ChunkStore
  private listed: { at: number; job: Promise<Markets> } | undefined
  private readonly answered = new Set<string>()
  private readonly absent = new Set<string>()
  private readonly asking = new Map<string, Promise<Page>>()
  private readonly newest = new Map<string, { at: number; page: Promise<Tail> }>()
  /** Where what Hyperliquid has begins, found by asking. It only keeps so many candles, so this moves and is not kept. */
  private readonly origins = new Map<string, number>()
  private saving: Promise<void> = Promise.resolve()
  private events: FeedEvents | null = null
  private link: Upstream | null = null
  private wanted: Wanted = { bars: new Map(), quotes: new Set() }
  private readonly sent = new Set<string>()
  private readonly refused = new Set<string>()
  /** The newest two bars the stream told of, per series. */
  private readonly fresh = new Map<string, BarTuple[]>()
  private readonly lasts = new Map<string, number>()
  private readonly opens = new Map<string, number>()
  private outbox: object[] = []
  private draining: ReturnType<typeof setInterval> | undefined
  private pinging: ReturnType<typeof setInterval> | undefined
  private retry: ReturnType<typeof setTimeout> | undefined
  private diffing = false
  private openedAt = 0

  constructor(store: ChunkStore) {
    this.store = store
  }

  private ask(question: object, candles = 0, limits?: Limiter[]): Promise<unknown> {
    const cost = Array<Limiter>(2 + Math.ceil(candles / 600)).fill(this.turns)
    return getJson(REST, this.name, limits ? [...limits, ...cost] : cost, isList, question)
  }

  private load(): Promise<Markets> {
    const job = Promise.all([
      this.ask({ type: 'metaAndAssetCtxs', dex: GROUP }),
      this.ask({ type: 'perpConciseAnnotations' }),
    ]).then(([markets, notes]) => readMarkets(markets, notes))
    const held = (this.listed = { at: Date.now(), job })
    job.catch(() => this.listed === held && (this.listed = undefined))
    return job
  }

  async symbols(): Promise<SymbolInfo[]> {
    return (await this.load()).symbols
  }

  /**
   * Every name Hyperliquid knows, or null when that cannot be found out. It answers a question about an
   * unknown name like a server that broke, and closes the connection that subscribes to one.
   */
  private names(): Promise<Set<string> | null> {
    const held = this.listed && Date.now() - this.listed.at < NAMES_TTL_MS ? this.listed.job : this.load()
    return held.then(
      (markets) => markets.names,
      () => null,
    )
  }

  /** What opens in [from, to), both on a boundary and no more than 5000 intervals apart. */
  private async candles(native: string, tf: Timeframe, from: number, to: number): Promise<Page> {
    if (!NAME.test(native) || this.absent.has(native)) throw unlisted()
    const rows = (to - from) / tfSeconds(tf)
    const req = { coin: coin(native), interval: interval(tf), startTime: from * 1000, endTime: to * 1000 - 1 }
    const read = (body: unknown): Page => {
      const times = (body as unknown[]).map((r) => (isRow(r) ? num(r['t']) / 1000 : NaN)).filter((t) => t >= from && t < to)
      return { since: times.length ? Math.min(...times) : null, bars: readCandles(body).filter((b) => b[0] >= from && b[0] < to) }
    }
    if (this.answered.has(native)) return read(await this.ask({ type: 'candleSnapshot', req }, rows))
    // The first time, the names are asked for beside the candles: the tries for a name that is not there take
    // seconds to run out. They pause a limiter of their own, so that the other charts do not wait with them.
    const answer = this.ask({ type: 'candleSnapshot', req }, rows, [new Limiter(10, 10)])
    const checked = this.names().then((names) => {
      if (!names || names.has(native)) return answer
      this.absent.add(native)
      throw unlisted()
    })
    answer.catch(() => {})
    const page = read(await Promise.race([answer, checked]))
    this.answered.add(native)
    return page
  }

  private chunkId = (native: string, tf: Timeframe, index: number): string => `hyperliquid:${native}|${tf}|${index}`

  /** Asks for [from, to) once, however many charts want it. */
  private window(native: string, tf: Timeframe, from: number, to: number): Promise<Page> {
    const key = `${native}|${tf}|${from}|${to}`
    let job = this.asking.get(key)
    if (!job) {
      job = this.candles(native, tf, from, to).finally(() => this.asking.delete(key))
      this.asking.set(key, job)
    }
    return job
  }

  /** Files [from, to) as known, with or without bars, so that history grows the longer the app is used. */
  private file(native: string, tf: Timeframe, from: number, to: number, bars: BarTuple[]): void {
    this.saving = this.saving.then(() => this.keep(native, tf, from, to, bars)).catch(() => {})
  }

  private async keep(native: string, tf: Timeframe, from: number, to: number, bars: BarTuple[]): Promise<void> {
    const width = CHUNK_BARS * tfSeconds(tf)
    // What is not over yet is never kept.
    const until = Math.min(to, bucketStart(now() - SETTLE_S, tf))
    for (let i = Math.floor(from / width); i * width < until; i++) {
      const lo = Math.max(from, i * width)
      const hi = Math.min(until, (i + 1) * width)
      const id = this.chunkId(native, tf, i)
      const old = await this.store.get(id)
      if (old && old.from <= lo && old.to >= hi) continue
      this.store.put(id, joinChunks(old, { from: lo, to: hi, bars: bars.filter((b) => b[0] >= lo && b[0] < hi) }))
    }
  }

  /** Kept bars directly before `end` with nothing unknown in between, newest block first. */
  private async stored(native: string, tf: Timeframe, end: number, need: number): Promise<{ bars: BarTuple[]; from: number }> {
    await this.saving
    const width = CHUNK_BARS * tfSeconds(tf)
    let bars: BarTuple[] = []
    let from = end
    while (bars.length < need && from > 0) {
      const chunk = await this.store.get(this.chunkId(native, tf, Math.floor((from - 1) / width)))
      if (!chunk || chunk.to < from || chunk.from >= from) break
      const edge = from
      bars = [...chunk.bars.filter((b) => b[0] < edge), ...bars]
      from = chunk.from
    }
    return { bars, from }
  }

  /**
   * What there is up to now. It begins where the kept bars end when that is not long ago, so that the two
   * join without a hole; otherwise `rows` intervals back.
   */
  private tail(native: string, tf: Timeframe, rows: number): Promise<Tail> {
    const size = tfSeconds(tf)
    const width = CHUNK_BARS * size
    const top = bucketStart(now(), tf) + size
    const key = `${native}|${tf}`
    const held = this.newest.get(key)
    if (held && Date.now() - held.at < NEWEST_TTL_MS) return held.page
    const page = (async (): Promise<Tail> => {
      await this.saving
      const last = Math.floor((top - 1) / width)
      const kept = (await this.store.get(this.chunkId(native, tf, last))) ?? (await this.store.get(this.chunkId(native, tf, last - 1)))
      const from = kept ? kept.to : Math.floor((top - Math.min(rows, MOST_ROWS) * size) / width) * width
      const got = await this.window(native, tf, from, top)
      // Before its first candle Hyperliquid has nothing, and after its last trade it sends nothing.
      if (got.since !== null) this.file(native, tf, got.since, top, got.bars)
      else if (kept) this.file(native, tf, from, top, [])
      if (got.since !== null && got.since > from) this.origins.set(key, got.since)
      return { ...got, from, joined: !!kept }
    })()
    this.newest.set(key, { at: Date.now(), page })
    page.catch(() => this.newest.get(key)?.page === page && this.newest.delete(key))
    if (this.newest.size > 60) this.newest.delete(this.newest.keys().next().value!)
    return page
  }

  async history(native: string, tf: Timeframe, before: number | null, need: number): Promise<HistoryPage> {
    const size = tfSeconds(tf)
    const width = CHUNK_BARS * size
    const key = `${native}|${tf}`
    const top = bucketStart(now(), tf) + size
    const end = Math.min(before ?? Infinity, top)
    let bars: BarTuple[] = []
    let from = end
    // Whoever asks for what lies before a bar has seen that bar.
    let seen = before !== null
    // Stretches that came back empty. They were quiet only if Hyperliquid has something older.
    let silent: [from: number, to: number][] = []
    if (end > bucketStart(now() - SETTLE_S, tf)) {
      const newest = await this.tail(native, tf, need + 2)
      bars = newest.bars.filter((b) => b[0] < end)
      from = newest.from
      // What Hyperliquid has begins after the kept bars end: what lies between is lost, not quiet.
      if (newest.since !== null && newest.since > from) return { bars, from: 0, end: true }
      // Kept bars before a silence show that it is one.
      if (newest.since !== null || newest.joined) seen = true
      else silent.push([from, top])
    }
    let dense = 1
    // Two spare bars tell whether scrolling on will find more.
    for (let asked = 0; bars.length < need + 2; asked++) {
      if (silent.length === 0) {
        const kept = await this.stored(native, tf, from, need + 2 - bars.length)
        bars = [...kept.bars, ...bars]
        from = kept.from
        if (bars.length >= need + 2) break
      }
      // From its very first bar on, the start of an aggregated bar is not missing, there was none.
      if (from <= (this.origins.get(key) ?? 0)) return { bars, from: 0, end: true }
      if (asked >= MOST_ASKS) {
        // The next page goes on from here: what was learned is kept.
        if (bars.length > 0 || seen) break
        // Not one candle in all that time: as good as never traded.
        return { bars, from: 0, end: true }
      }
      const rows = seen ? Math.min(MOST_ROWS, Math.max(CHUNK_BARS, Math.ceil((need + 2 - bars.length) / dense))) : MOST_ROWS
      const start = Math.max(0, Math.floor((from - rows * size) / width) * width)
      const got = await this.window(native, tf, start, from)
      if (got.since === null) {
        if (seen) {
          this.origins.set(key, from)
          return { bars, from: 0, end: true }
        }
        // Nothing since the last trade, whenever that was: look further back.
        silent.push([start, from])
        from = start
        continue
      }
      this.file(native, tf, got.since, from, got.bars)
      for (const [lo, hi] of silent) this.file(native, tf, lo, hi, [])
      silent = []
      seen = true
      bars = [...got.bars, ...bars]
      if (got.since > start) {
        this.origins.set(key, got.since)
        return { bars, from: 0, end: true }
      }
      dense = Math.max(got.bars.length, 1) / ((from - start) / size)
      from = start
    }
    return { bars, from, end: false }
  }

  async recent(native: string, tf: Timeframe, count: number): Promise<BarTuple[]> {
    const newest = await this.tail(native, tf, count + 1)
    const lost = newest.since !== null && newest.since > newest.from
    const older = newest.bars.length < count && !lost ? (await this.stored(native, tf, newest.from, count - newest.bars.length)).bars : []
    const bars = [...older, ...newest.bars]
    // The stream may have told of a later state than this answer holds. More volume is more trades seen.
    for (const live of this.fresh.get(`${native}|${tf}`) ?? []) {
      const at = bars.findIndex((b) => b[0] === live[0])
      if (at >= 0 && live[5] >= bars[at]![5]) bars[at] = live
      else if (at < 0 && live[0] > (bars[bars.length - 1]?.[0] ?? 0)) bars.push(live)
    }
    return bars.slice(-count)
  }

  start(events: FeedEvents): void {
    this.events = events
    this.link = new Upstream({
      url: WS,
      onState: (state) => {
        if (state !== 'live' && state !== 'idle' && Date.now() - this.openedAt < SOON_MS) this.listed = undefined
        events.state(state)
      },
      onOpen: (again) => {
        this.openedAt = Date.now()
        this.sent.clear()
        this.fresh.clear()
        this.outbox = []
        void this.diff()
        if (again) events.reconnected()
      },
      onMessage: (msg) => this.receive(msg),
    })
  }

  want(wanted: Wanted): void {
    this.wanted = wanted
    const on = wanted.bars.size + wanted.quotes.size > 0
    this.link?.want(on)
    if (on && !this.pinging) this.pinging = setInterval(() => this.link?.send({ method: 'ping' }), PING_MS)
    if (!on) {
      clearInterval(this.pinging)
      clearTimeout(this.retry)
      this.pinging = this.retry = undefined
    }
    if (this.diffing) return
    this.diffing = true
    // Sixteen charts subscribe in one go; look at them together.
    setTimeout(() => {
      this.diffing = false
      void this.diff()
    }, 20)
  }

  private async diff(): Promise<void> {
    if (!this.link?.live) return
    const names = await this.names()
    if (!this.link?.live) return
    clearTimeout(this.retry)
    if (!names) {
      this.retry = setTimeout(() => void this.diff(), NAMES_RETRY_MS)
      return
    }
    // One name that Hyperliquid does not know would cost the connection.
    const asks = (native: string): boolean => {
      if (names.has(native)) return true
      if (!this.refused.has(native)) {
        this.refused.add(native)
        this.events?.refused(native, `Hyperliquid does not list ${native}.`)
      }
      return false
    }
    // Charts first: they are what the limit must never cost.
    const goal: string[] = []
    for (const [native, tfs] of this.wanted.bars) if (asks(native)) for (const tf of tfs) goal.push(`candle|${native}|${tf}`)
    // The last trade is the price, and the day's figures hold the price of a day ago.
    for (const native of this.wanted.quotes) if (asks(native)) goal.push(`trades|${native}`, `day|${native}`)
    const want = new Set(goal.slice(0, MOST_STREAMS))
    for (const stream of want) {
      if (this.sent.has(stream)) continue
      this.sent.add(stream)
      this.say({ method: 'subscribe', subscription: subscription(stream) })
    }
    for (const stream of [...this.sent]) {
      if (want.has(stream)) continue
      this.sent.delete(stream)
      this.say({ method: 'unsubscribe', subscription: subscription(stream) })
      const [type, native = '', tf = ''] = stream.split('|')
      if (type === 'candle') this.fresh.delete(`${native}|${tf}`)
      else if (type === 'trades') this.lasts.delete(native)
      // The price of a day ago moves on while nobody listens.
      else this.opens.delete(native)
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
    const data = msg['data']
    if (!events) return
    if (msg['channel'] === 'subscriptionResponse') {
      // Hyperliquid sends no candle until the next trade, so the chart fetches the bars up to now.
      const asked = isRow(data) && data['method'] === 'subscribe' && isRow(data['subscription']) ? data['subscription'] : null
      const native = asked?.['type'] === 'candle' ? nativeOf(asked['coin']) : null
      if (native) events.ready(native)
    } else if (msg['channel'] === 'candle') {
      const native = isRow(data) ? nativeOf(data['s']) : null
      const tf = isRow(data) ? NATIVE.find((n) => interval(n) === data['i']) : undefined
      const bar = readCandle(data)
      if (!native || !tf || !bar || !this.sent.has(`candle|${native}|${tf}`)) return
      const before = (this.fresh.get(`${native}|${tf}`) ?? []).filter((b) => b[0] < bar[0])
      this.fresh.set(`${native}|${tf}`, [...before.slice(-1), bar])
      events.bar(native, tf, bar)
    } else if (msg['channel'] === 'trades') {
      // The first message holds the trades made before, the oldest first.
      const trades = (Array.isArray(data) ? data : []).filter(isRow)
      const newest = trades.reduce<Row | null>((a, b) => (a && num(a['time']) > num(b['time']) ? a : b), null)
      const native = nativeOf(newest?.['coin'])
      const price = num(newest?.['px'])
      if (!native || !(price > 0) || !this.sent.has(`trades|${native}`)) return
      this.lasts.set(native, price)
      events.quote(native, price, this.opens.get(native) ?? null)
    } else if (msg['channel'] === 'activeAssetCtx') {
      // Once a second, whether or not anything changed.
      const native = isRow(data) ? nativeOf(data['coin']) : null
      const open = isRow(data) && isRow(data['ctx']) ? num(data['ctx']['prevDayPx']) : NaN
      if (!native || !(open > 0) || !this.sent.has(`day|${native}`) || this.opens.get(native) === open) return
      this.opens.set(native, open)
      const last = this.lasts.get(native)
      if (last !== undefined) events.quote(native, last, open)
    }
  }
}
