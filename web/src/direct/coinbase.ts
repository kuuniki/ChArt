import { bucketStart, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, SymbolInfo } from '../lib/types'
import { volumeOf } from './catalog'
import { CHUNK_BARS, type ChunkStore } from './chunks'
import type { Feed, FeedEvents, HistoryPage, Wanted } from './feed'
import { getJson, Limiter, orElse } from './http'
import { nameOf } from './names'
import { orderBars, tidy } from './timeframes'
import { Upstream } from './upstream'

const REST = 'https://api.exchange.coinbase.com'
const WS = 'wss://ws-feed.exchange.coinbase.com'
/** The exchange corrects very recent candles, and its cache may hold a copy five minutes old. */
const SETTLE_S = 600
/**
 * Blocks fetched for one page. A longer request comes back short with more to follow, which keeps sixteen
 * charts that open together within the public limit and the app's timeout.
 */
const MAX_BLOCKS = 4
/** Extra blocks to look through when all of those turn out empty. */
const MAX_EMPTY = 3
const TAIL_TTL_MS = 1500
/** How long the list of symbols waits for the volumes. */
const EXTRA_MS = 4000
/** Always subscribed to, so that a healthy connection is never silent. */
const PULSE = 'BTC-USD'
const NATIVE: readonly Timeframe[] = ['1m', '5m', '15m', '1h', '1D']

const now = () => Math.floor(Date.now() / 1000)
const num = (x: unknown): number => (typeof x === 'string' || typeof x === 'number' ? Number(x) : NaN)

/** Coinbase sends `[time, low, high, open, close, volume]`, newest first. */
export function readCandles(rows: unknown): BarTuple[] {
  if (!Array.isArray(rows)) return []
  return orderBars(
    rows
      .filter((r): r is unknown[] => Array.isArray(r) && r.length >= 6)
      .map((r) => [num(r[0]), num(r[3]), num(r[2]), num(r[1]), num(r[4]), tidy(num(r[5]))] as BarTuple),
  )
}

export class Coinbase implements Feed {
  readonly id = 'coinbase'
  readonly name = 'Coinbase'
  readonly notes = 'Live trades and full history from Coinbase Exchange. Prices are from this exchange only.'
  readonly native = NATIVE
  readonly live = 'trades' as const
  // Public limit: 10 requests a second per IP address, bursts up to 15. The margin leaves room for a second tab.
  private readonly limits = [new Limiter(7, 6)]
  private readonly store: ChunkStore
  private readonly loading = new Map<string, Promise<BarTuple[]>>()
  private readonly tails = new Map<string, { at: number; bars: Promise<BarTuple[]> }>()
  private events: FeedEvents | null = null
  private link: Upstream | undefined
  private wanted: Wanted = { bars: new Map(), quotes: new Set() }
  // `ticker` tells of every trade. `ticker_batch` would only report every five seconds.
  private readonly sent = { matches: new Set<string>(), ticker: new Set<string>() }
  private acked = new Set<string>()
  private readonly refused = new Set<string>()
  private readonly lastTrade = new Map<string, number>()
  private diffing = false

  constructor(store: ChunkStore) {
    this.store = store
  }

  async symbols(): Promise<SymbolInfo[]> {
    const isMap = (b: unknown) => (typeof b === 'object' && b !== null && !Array.isArray(b) ? 'ok' : 'bad')
    const [rows, stats] = await Promise.all([
      getJson(`${REST}/products`, this.name, this.limits, (b) => (Array.isArray(b) ? 'ok' : 'bad')),
      // How much each market trades. The list is worth having without it, so it neither waits long for this
      // nor lets its retries hold back the candles.
      orElse(getJson(`${REST}/products/stats`, this.name, [new Limiter(1, 1)], isMap), EXTRA_MS, {}),
    ])
    return (rows as Record<string, unknown>[])
      .filter((p) => p['status'] === 'online' && typeof p['id'] === 'string')
      .map((p) => {
        const base = String(p['base_currency'])
        const day = (stats as Record<string, { stats_24hour?: { volume?: unknown } } | undefined>)[String(p['id'])]
        return {
          id: `coinbase:${String(p['id'])}`,
          provider: 'coinbase',
          base,
          quote: String(p['quote_currency']),
          name: nameOf(base),
          tick: num(p['quote_increment']) || 0.01,
          kind: 'crypto',
          ...volumeOf(day?.stats_24hour?.volume),
        }
      })
  }

  private async fetchCandles(native: string, tf: Timeframe, from: number, last: number): Promise<BarTuple[]> {
    const size = tfSeconds(tf)
    const url = `${REST}/products/${encodeURIComponent(native)}/candles?granularity=${size}&start=${from}&end=${last}`
    const rows = await getJson(url, this.name, this.limits, (b) => (Array.isArray(b) ? 'ok' : 'bad'))
    return readCandles(rows).filter((b) => b[0] >= from && b[0] <= last)
  }

  /**
   * One block, complete up to now. `end` is the current second rather than a round number: Coinbase's edge
   * cache keeps an answer for five minutes per URL, which would freeze the forming bar.
   */
  private block(native: string, tf: Timeframe, index: number): Promise<BarTuple[]> {
    const width = CHUNK_BARS * tfSeconds(tf)
    const from = index * width
    const to = from + width
    const id = `coinbase:${native}|${tf}|${index}`
    if (to + SETTLE_S > now()) {
      const held = this.tails.get(id)
      if (held && Date.now() - held.at < TAIL_TTL_MS) return held.bars
      const bars = this.fetchCandles(native, tf, from, Math.min(now(), to - 1))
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
        const bars = await this.fetchCandles(native, tf, from, to - tfSeconds(tf))
        this.store.put(id, { from, to, bars })
        return bars
      })().finally(() => this.loading.delete(id))
      this.loading.set(id, job)
    }
    return job
  }

  async history(native: string, tf: Timeframe, before: number | null, need: number): Promise<HistoryPage> {
    const size = tfSeconds(tf)
    const width = CHUNK_BARS * size
    const originKey = `origin:coinbase:${native}`
    let origin = await this.store.getMeta<number>(originKey)
    const end = Math.min(before ?? Infinity, bucketStart(now(), tf) + size)
    let index = Math.floor((end - 1) / width)
    const blocks = Math.min(MAX_BLOCKS, Math.max(1, Math.ceil((need - (end - index * width) / size) / CHUNK_BARS) + 1))
    // The common case needs several blocks, so ask for them together.
    for (let i = 0; i < blocks; i++) {
      if (origin !== undefined && (index - i + 1) * width <= origin) break
      this.block(native, tf, index - i).catch(() => {})
    }
    let bars: BarTuple[] = []
    let from = end
    for (let used = 0; bars.length < need; used++) {
      if (used >= blocks && (bars.length > 0 || used >= blocks + MAX_EMPTY)) break
      if (origin !== undefined && from <= origin) return { bars, from, end: true }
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
        origin = bars[0]?.[0] ?? from
        if (bars.length > 0) this.store.putMeta(originKey, bucketStart(origin, '1D'))
        return { bars, from: 0, end: true }
      }
      index = Math.min(index - 1, Math.floor((traded + 86400 - 1) / width))
      from = Math.min(from, traded + 86400)
    }
    return { bars, from, end: origin !== undefined && from <= origin }
  }

  /** Open time of the newest day with trades that opens before `t`, or null when there is none. */
  private async lastDayBefore(native: string, t: number): Promise<number | null> {
    const width = CHUNK_BARS * 86400
    const index = Math.floor((t - 1) / width)
    // Two blocks: a pause of more than 300 days counts as the start of trading.
    for (const i of [index, index - 1]) {
      const day = (await this.block(native, '1D', i)).filter((b) => b[0] < t).pop()
      if (day) return day[0]
    }
    return null
  }

  recent(native: string, tf: Timeframe, count: number): Promise<BarTuple[]> {
    return this.fetchCandles(native, tf, bucketStart(now(), tf) - (count - 1) * tfSeconds(tf), now())
  }

  start(events: FeedEvents): void {
    this.events = events
    this.link = new Upstream({
      url: WS,
      onState: (state) => events.state(state),
      onOpen: (again) => {
        this.acked.clear()
        this.sent.matches.clear()
        this.sent.ticker.clear()
        this.lastTrade.clear()
        this.link!.send({ type: 'subscribe', product_ids: [PULSE], channels: ['heartbeat'] })
        this.diff()
        if (again) events.reconnected()
      },
      onMessage: (msg) => this.receive(msg),
    })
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
    const goals = { matches: this.wanted.bars, ticker: this.wanted.quotes }
    for (const channel of ['matches', 'ticker'] as const) {
      const sent = this.sent[channel]
      const goal = goals[channel]
      const add = [...goal.keys()].filter((n) => !sent.has(n) && !this.refused.has(n))
      const drop = [...sent].filter((n) => !goal.has(n))
      if (add.length) this.link.send({ type: 'subscribe', product_ids: add, channels: [channel] })
      if (drop.length) this.link.send({ type: 'unsubscribe', product_ids: drop, channels: [channel] })
      for (const n of add) sent.add(n)
      for (const n of drop) {
        sent.delete(n)
        if (channel === 'matches') this.lastTrade.delete(n)
      }
    }
  }

  private receive(msg: Record<string, unknown>): void {
    const native = msg['product_id']
    if (msg['type'] === 'subscriptions') return this.confirmed(msg['channels'])
    if (msg['type'] === 'error') return this.failed(String(msg['reason'] ?? ''))
    if (typeof native !== 'string' || !this.events) return
    if (msg['type'] === 'match' || msg['type'] === 'last_match') {
      const id = num(msg['trade_id'])
      const last = this.lastTrade.get(native)
      this.lastTrade.set(native, Math.max(id, last ?? 0))
      // `last_match` repeats a trade from before the subscription.
      if (msg['type'] === 'last_match') return
      if (last !== undefined && id <= last) return
      const price = num(msg['price'])
      const size = num(msg['size'])
      const time = Date.parse(String(msg['time'])) / 1000
      if (!(price > 0) || !(size >= 0) || !Number.isFinite(time)) return
      this.events.trade(native, time, price, size)
      // Ids count up by one per product, so a jump means lost trades.
      if (last !== undefined && id > last + 1) this.events.missed(native)
    } else if (msg['type'] === 'ticker') {
      const price = num(msg['price'])
      const open = num(msg['open_24h'])
      if (price > 0) this.events.quote(native, price, open > 0 ? open : null)
    }
  }

  private confirmed(channels: unknown): void {
    const list = (Array.isArray(channels) ? channels : []) as { name?: string; product_ids?: string[] }[]
    const active = new Set(list.find((c) => c.name === 'matches')?.product_ids ?? [])
    const fresh = [...active].filter((n) => !this.acked.has(n))
    this.acked = active
    for (const n of fresh) this.events?.ready(n)
  }

  /** One unknown product makes Coinbase refuse the whole message, so leave it out and ask again. */
  private failed(reason: string): void {
    const bad = /^(\S+) is not a valid product/.exec(reason)?.[1]
    if (!bad || this.refused.has(bad)) return
    this.refused.add(bad)
    this.events?.refused(bad, `Coinbase does not list ${bad}.`)
    this.sent.matches.clear()
    this.sent.ticker.clear()
    this.diff()
  }
}
