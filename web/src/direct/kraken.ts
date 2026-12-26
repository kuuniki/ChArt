import { bucketStart, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, FeedState, SymbolInfo } from '../lib/types'
import { volumeOf } from './catalog'
import { CHUNK_BARS, joinChunks, type ChunkStore } from './chunks'
import type { Feed, FeedEvents, HistoryPage, Wanted } from './feed'
import { getJson, Limiter, orElse, type Verdict } from './http'
import { nameOf } from './names'
import { orderBars, tidy } from './timeframes'
import { Upstream } from './upstream'

const REST = 'https://api.kraken.com/0/public'
const WS = 'wss://ws.kraken.com/v2'
/** Kraken returns at most this many bars, always the newest. */
const NEWEST = 720
const NEWEST_TTL_MS = 2000
const SETTLE_S = 60
/** How long the list of symbols waits for the volumes. */
const EXTRA_MS = 4000
const NATIVE: readonly Timeframe[] = ['1m', '5m', '15m', '30m', '1h', '4h', '1D']
const FIAT = new Set(['USD', 'EUR', 'GBP', 'JPY', 'CHF', 'CAD', 'AUD', 'AED', 'NZD'])
/** The pair list still uses Kraken's old codes; OHLC and the v2 socket want the common ones. */
const MODERN: Record<string, string> = { XBT: 'BTC', XDG: 'DOGE' }

const now = () => Math.floor(Date.now() / 1000)
const num = (x: unknown): number => (typeof x === 'string' || typeof x === 'number' ? Number(x) : NaN)
const modern = (code: string): string => MODERN[code] ?? code

function judge(body: unknown): Verdict {
  const errors = (body as { error?: unknown } | null)?.error
  if (!Array.isArray(errors)) return 'bad'
  const text = errors.join(' ')
  if (!text) return 'ok'
  if (/Unknown asset pair|Invalid asset pair/i.test(text)) return 'unknown'
  return /Rate limit|Too many requests|Throttled|Unavailable|Busy/i.test(text) ? 'busy' : 'bad'
}

/** Kraken sends `[time, open, high, low, close, vwap, volume, count]`, oldest first. */
export function readOhlc(body: unknown): BarTuple[] {
  const result = (body as { result?: Record<string, unknown> }).result ?? {}
  const rows = Object.entries(result).find(([k, v]) => k !== 'last' && Array.isArray(v))?.[1] as unknown[][] | undefined
  return orderBars(
    (rows ?? []).map((r) => [num(r[0]), num(r[1]), num(r[2]), num(r[3]), num(r[4]), tidy(num(r[6]))] as BarTuple),
  )
}

interface Link {
  up: Upstream
  goal: Set<string>
  sent: Set<string>
  state: FeedState
  again: boolean
}

export class Kraken implements Feed {
  readonly id = 'kraken'
  readonly name = 'Kraken'
  readonly notes =
    'Live bars from Kraken. It only hands out the newest 720 bars per timeframe. ' +
    'Older ones are kept on this device as you use it.'
  readonly native = NATIVE
  readonly live = 'bars' as const
  // Kraken limits public calls to about one a second per IP address and pair.
  private readonly all = new Limiter(2, 4)
  private readonly perPair = new Map<string, Limiter>()
  private readonly store: ChunkStore
  private readonly newest = new Map<string, { at: number; bars: Promise<BarTuple[]> }>()
  private saving: Promise<void> = Promise.resolve()
  private events: FeedEvents | null = null
  /**
   * Kraken allows one bar interval per symbol and connection ("Already subscribed to one ohlc interval on
   * this symbol"), so every interval in use gets its own. Quotes share one more, under the key null.
   */
  private readonly links = new Map<Timeframe | null, Link>()
  private wanted: Wanted = { bars: new Map(), quotes: new Set() }
  private diffing = false

  constructor(store: ChunkStore) {
    this.store = store
  }

  async symbols(): Promise<SymbolInfo[]> {
    const [body, ticker] = await Promise.all([
      getJson(`${REST}/AssetPairs`, this.name, [this.all], judge),
      // How much each market trades, under the same names. The list is worth having without it, so it neither
      // waits long for this nor lets its retries hold back the bars.
      orElse(getJson(`${REST}/Ticker`, this.name, [new Limiter(1, 1)], judge), EXTRA_MS, null),
    ])
    const pairs = Object.entries((body as { result: Record<string, Record<string, unknown>> }).result)
    const days = (ticker as { result?: Record<string, { v?: unknown } | undefined> } | null)?.result ?? {}
    return pairs
      .filter(([, p]) => p['status'] === 'online' && typeof p['wsname'] === 'string')
      .map(([key, p]) => {
        const [base = '', quote = ''] = String(p['wsname']).split('/').map(modern)
        // `v` is today and the last 24 hours.
        const day = days[key]?.v
        return {
          id: `kraken:${base}/${quote}`,
          provider: 'kraken',
          base,
          quote,
          name: nameOf(base),
          tick: num(p['tick_size']) || 10 ** -num(p['pair_decimals']) || 0.01,
          kind: FIAT.has(base) && FIAT.has(quote) ? 'forex' : 'crypto',
          ...volumeOf(Array.isArray(day) ? day[1] : undefined),
        }
      })
  }

  private fetchNewest(native: string, tf: Timeframe): Promise<BarTuple[]> {
    const key = `${native}|${tf}`
    const held = this.newest.get(key)
    if (held && Date.now() - held.at < NEWEST_TTL_MS) return held.bars
    let limit = this.perPair.get(native)
    if (!limit) this.perPair.set(native, (limit = new Limiter(1, 2)))
    const url = `${REST}/OHLC?${new URLSearchParams({ pair: native, interval: String(tfSeconds(tf) / 60) })}`
    const bars = getJson(url, this.name, [limit, this.all], judge).then((body) => {
      const got = readOhlc(body)
      this.saving = this.saving.then(() => this.keep(native, tf, got)).catch(() => {})
      return got
    })
    this.newest.set(key, { at: Date.now(), bars })
    bars.catch(() => this.newest.delete(key))
    if (this.newest.size > 60) this.newest.delete(this.newest.keys().next().value!)
    return bars
  }

  /** Files the closed bars in blocks, so history grows beyond 720 bars the longer the app is used. */
  private async keep(native: string, tf: Timeframe, bars: BarTuple[]): Promise<void> {
    const first = bars[0]
    if (!first) return
    if (bars.length < NEWEST) this.store.putMeta(`origin:kraken:${native}|${tf}`, first[0])
    const size = tfSeconds(tf)
    const width = CHUNK_BARS * size
    const to = bucketStart(now() - SETTLE_S, tf)
    for (let i = Math.floor(first[0] / width); i * width < to; i++) {
      const from = Math.max(first[0], i * width)
      const until = Math.min(to, (i + 1) * width)
      const id = `kraken:${native}|${tf}|${i}`
      const old = await this.store.get(id)
      if (old && old.from <= from && old.to >= until) continue
      const fresh = { from, to: until, bars: bars.filter((b) => b[0] >= from && b[0] < until) }
      this.store.put(id, joinChunks(old, fresh))
    }
  }

  /** Stored bars directly before `end` with nothing unknown in between, newest block first. */
  private async stored(native: string, tf: Timeframe, end: number, need: number): Promise<HistoryPage> {
    await this.saving
    const width = CHUNK_BARS * tfSeconds(tf)
    let bars: BarTuple[] = []
    let from = end
    while (bars.length < need) {
      const chunk = await this.store.get(`kraken:${native}|${tf}|${Math.floor((from - 1) / width)}`)
      if (!chunk || chunk.to < from || chunk.from >= from) break
      const edge = from
      bars = [...chunk.bars.filter((b) => b[0] < edge), ...bars]
      from = chunk.from
    }
    return { bars, from, end: false }
  }

  async history(native: string, tf: Timeframe, before: number | null, need: number): Promise<HistoryPage> {
    const newest = await this.fetchNewestIf(native, tf, before)
    const start = newest?.[0]?.[0]
    let bars: BarTuple[] = []
    let from = before ?? now() + 1
    if (newest && start !== undefined && start < from) {
      const edge = from
      bars = newest.filter((b) => b[0] < edge)
      from = start
    }
    // Two spare bars tell whether scrolling on will find more.
    if (bars.length < need + 2) {
      const older = await this.stored(native, tf, from, need + 2 - bars.length)
      bars = [...older.bars, ...bars]
      from = older.from
    }
    // From its very first bar on, the start of an aggregated bar is not missing, there was none.
    const origin = await this.store.getMeta<number>(`origin:kraken:${native}|${tf}`)
    return { bars, from: origin !== undefined && from <= origin ? 0 : from, end: true }
  }

  /** The newest bars are only asked for when the store does not reach up to `before`. */
  private async fetchNewestIf(native: string, tf: Timeframe, before: number | null): Promise<BarTuple[] | null> {
    if (before !== null && (await this.stored(native, tf, before, 1)).bars.length > 0) return null
    return this.fetchNewest(native, tf)
  }

  async recent(native: string, tf: Timeframe, count: number): Promise<BarTuple[]> {
    return (await this.fetchNewest(native, tf)).slice(-count)
  }

  start(events: FeedEvents): void {
    this.events = events
  }

  want(wanted: Wanted): void {
    this.wanted = wanted
    if (this.diffing) return
    this.diffing = true
    // Sixteen charts subscribe in one go; send that as one message.
    setTimeout(() => {
      this.diffing = false
      this.diff()
    }, 20)
  }

  private diff(): void {
    const goal = new Map<Timeframe | null, Set<string>>()
    for (const [native, tfs] of this.wanted.bars)
      for (const tf of tfs) goal.set(tf, (goal.get(tf) ?? new Set()).add(native))
    if (this.wanted.quotes.size) goal.set(null, new Set(this.wanted.quotes))
    for (const key of new Set([...goal.keys(), ...this.links.keys()])) {
      let link = this.links.get(key)
      if (!link) this.links.set(key, (link = this.connect(key)))
      link.goal = goal.get(key) ?? new Set()
      link.up.want(link.goal.size > 0)
      this.sync(key, link)
    }
  }

  private connect(key: Timeframe | null): Link {
    const link: Link = {
      goal: new Set(),
      sent: new Set(),
      state: 'idle',
      again: false,
      up: new Upstream({
        url: WS,
        onState: (state, again) => {
          link.state = state
          link.again = again
          this.report()
        },
        onOpen: (again) => {
          link.sent.clear()
          this.sync(key, link)
          if (again) this.events?.reconnected()
        },
        onMessage: (msg) => this.receive(msg),
      }),
    }
    return link
  }

  private sync(key: Timeframe | null, { goal, sent, up }: Link): void {
    if (!up.live) return
    const ask = (method: string, symbol: string[]) => {
      if (symbol.length === 0) return
      const channel = key ? { channel: 'ohlc', interval: tfSeconds(key) / 60 } : { channel: 'ticker' }
      up.send({ method, params: { ...channel, symbol } })
    }
    const drop = [...sent].filter((n) => !goal.has(n))
    ask(
      'subscribe',
      [...goal].filter((n) => !sent.has(n)),
    )
    ask('unsubscribe', drop)
    for (const n of goal) sent.add(n)
    for (const n of drop) sent.delete(n)
  }

  /** One state for all connections. Opening another one beside a healthy one is no news. */
  private report(): void {
    const used = [...this.links.values()].filter((l) => l.state !== 'idle')
    const has = (state: FeedState) => used.some((l) => l.state === state)
    const lost = used.some((l) => l.state === 'connecting' && l.again)
    this.events?.state(!used.length ? 'idle' : has('down') ? 'down' : lost || !has('live') ? 'connecting' : 'live')
  }

  private receive(msg: Record<string, unknown>): void {
    const events = this.events
    if (!events) return
    if (msg['success'] === false && msg['method'] === 'subscribe') {
      const native = String(msg['symbol'] ?? '')
      if (/not supported|not found|invalid/i.test(String(msg['error'])) && native)
        events.refused(native, `Kraken does not list ${native}.`)
      return
    }
    const rows = Array.isArray(msg['data']) ? (msg['data'] as Record<string, unknown>[]) : []
    if (msg['channel'] === 'ohlc') {
      for (const r of rows) {
        const tf = NATIVE.find((n) => tfSeconds(n) === num(r['interval']) * 60)
        const t = Date.parse(String(r['interval_begin'])) / 1000
        const bar = [t, num(r['open']), num(r['high']), num(r['low']), num(r['close']), num(r['volume'])] as BarTuple
        if (tf && orderBars([bar]).length) events.bar(String(r['symbol']), tf, bar)
      }
    } else if (msg['channel'] === 'ticker') {
      for (const r of rows) {
        const last = num(r['last'])
        const open = last - num(r['change'])
        if (last > 0) events.quote(String(r['symbol']), last, open > 0 ? open : null)
      }
    }
  }
}
