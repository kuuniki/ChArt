import { bucketStart, isTimeframe, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, CandlesResponse, FeedState, ProviderInfo } from '../lib/types'
import { DirectError } from './errors'
import type { Feed } from './feed'
import { aggregate, baseOf, bucketCeil, orderBars, tidy } from './timeframes'

const LINGER_MS = 30000
/** A chart paints once a frame, so a bar goes out once a frame at most. A lone trade does not wait at all. */
const BAR_PACE_MS = 16
/** Prices in a list are read, not watched: five a second for each is plenty. */
const QUOTE_PACE_MS = 200
const KEEP = 12
const SEED_BARS = 10
/** The exchange's candle is final this long after the close. */
const RECHECK_MS = 3000
const GAP_REFETCH_MS = 10000

export type Sink = (msg: object) => void

/** Sends the newest value at most every `pace` milliseconds; `now` skips the wait. */
class Paced {
  private last = 0
  private timer: ReturnType<typeof setTimeout> | undefined
  private readonly pace: number
  private readonly make: () => object | null
  private readonly out: Sink

  constructor(pace: number, make: () => object | null, out: Sink) {
    this.pace = pace
    this.make = make
    this.out = out
  }

  push(now = false): void {
    const wait = this.last + this.pace - Date.now()
    // A wait longer than the pace means the clock of the device was set back.
    if (now || wait <= 0 || wait > this.pace) this.send()
    else this.timer ??= setTimeout(() => this.send(), wait)
  }

  private send(): void {
    this.stop()
    this.last = Date.now()
    const msg = this.make()
    if (msg) this.out(msg)
  }

  stop(): void {
    clearTimeout(this.timer)
    this.timer = undefined
  }
}

interface Topic {
  sinks: Set<Sink>
  paced: Paced
  linger: ReturnType<typeof setTimeout> | undefined
}

/** The last few bars of one native series, shared by every timeframe built from it. */
class BaseSeries {
  readonly native: string
  readonly tf: Timeframe
  readonly topics = new Map<Timeframe, Topic>()
  readonly symbol: string
  bars: BarTuple[] = []
  seeded = false
  /** Everything before this time is over. */
  private edge = -1
  private seeding = false
  private seedAgain = false
  private pending: { t: number; price: number; size: number }[] = []
  private recheck: ReturnType<typeof setTimeout> | undefined
  private lastGap = 0
  private readonly feed: Feed

  constructor(feed: Feed, native: string, tf: Timeframe) {
    this.feed = feed
    this.native = native
    this.tf = tf
    this.symbol = `${feed.id}:${native}`
  }

  dispose(): void {
    clearTimeout(this.recheck)
    for (const t of this.topics.values()) t.paced.stop()
    this.topics.clear()
  }

  /** The bar of `tf` that holds the newest base bar, or the one opening at `at`. */
  current(tf: Timeframe, at?: number): BarTuple | null {
    const last = this.bars[this.bars.length - 1]
    if (!last || !this.seeded) return null
    const start = at ?? bucketStart(last[0], tf)
    return (
      aggregate(
        this.bars.filter((b) => bucketStart(b[0], tf) === start),
        tf,
      )[0] ?? null
    )
  }

  message(tf: Timeframe, at?: number): object | null {
    const bar = this.current(tf, at)
    if (!bar) return null
    return { type: 'bar', symbol: this.symbol, tf, bar, closed: bar[0] + tfSeconds(tf) <= this.edge }
  }

  tell(make: (tf: Timeframe) => object): void {
    for (const [tf, topic] of this.topics) for (const sink of topic.sinks) sink(make(tf))
  }

  private announce(now = false): void {
    for (const t of this.topics.values()) t.paced.push(now)
  }

  private emitAt(tf: Timeframe, at: number): void {
    const msg = this.message(tf, at)
    if (msg) for (const sink of this.topics.get(tf)?.sinks ?? []) sink(msg)
  }

  /** `t` has been reached: bars that ended by then go out at once, marked as closed. */
  closeBefore(t: number): void {
    const edge = bucketStart(t, this.tf)
    const last = this.bars[this.bars.length - 1]
    if (!last || !this.seeded || edge <= this.edge) return
    const passed = this.edge
    this.edge = edge
    if (last[0] >= edge) return
    // A quiet market reaches many edges with the same last bar, which closes only once.
    const news = last[0] + tfSeconds(this.tf) > passed
    for (const [tf, topic] of this.topics) {
      const start = bucketStart(last[0], tf)
      const end = start + tfSeconds(tf)
      if (end <= edge && end > passed) {
        topic.paced.stop()
        this.emitAt(tf, start)
      } else if (news) topic.paced.push(true)
    }
    if (news && this.feed.live === 'trades') {
      clearTimeout(this.recheck)
      // Spread out: on the hour every chart closes a bar.
      this.recheck = setTimeout(() => void this.seed(), RECHECK_MS + Math.random() * 2000)
    }
  }

  private upsert(bar: BarTuple): void {
    const i = this.bars.findIndex((b) => b[0] >= bar[0])
    if (i < 0) this.bars.push(bar)
    else if (this.bars[i]![0] === bar[0]) this.bars[i] = bar
    else this.bars.splice(i, 0, bar)
    if (this.bars.length > KEEP) this.bars.splice(0, this.bars.length - KEEP)
  }

  /** An authoritative bar from the exchange's own bar stream. */
  onBar(bar: BarTuple): void {
    const last = this.bars[this.bars.length - 1]
    if (last && bar[0] > last[0]) this.closeBefore(bar[0])
    this.upsert(bar)
    this.seeded = true
    if (last && bar[0] < last[0]) for (const tf of this.topics.keys()) this.emitAt(tf, bucketStart(bar[0], tf))
    else this.announce()
  }

  onTrade(time: number, price: number, size: number): void {
    const t = bucketStart(time, this.tf)
    if (this.seeding) this.pending.push({ t, price, size })
    if (!this.seeded) return
    this.apply(t, price, size)
    this.announce()
  }

  private apply(t: number, price: number, size: number): void {
    const last = this.bars[this.bars.length - 1]
    if (!last || t > last[0]) {
      this.closeBefore(t)
      this.upsert([t, price, price, price, price, size])
    } else if (t === last[0] && last[0] + tfSeconds(this.tf) > this.edge) {
      // Trades of a closed bar are left to the check that follows each close.
      this.upsert([t, last[1], Math.max(last[2], price), Math.min(last[3], price), price, tidy(last[5] + size)])
    }
  }

  gap(): void {
    if (Date.now() - this.lastGap < GAP_REFETCH_MS) return
    this.lastGap = Date.now()
    void this.seed()
  }

  /** Takes the newest bars from REST and lays the trades that arrived meanwhile on top. */
  async seed(): Promise<void> {
    if (this.seeding) {
      this.seedAgain = true
      return
    }
    this.seeding = true
    this.pending = []
    let fresh: BarTuple[] | null = null
    try {
      fresh = await this.feed.recent(this.native, this.tf, SEED_BARS)
    } catch {
      if (!this.seeded && this.topics.size) {
        clearTimeout(this.recheck)
        this.recheck = setTimeout(() => void this.seed(), 10000)
      }
    }
    this.seeding = false
    const meanwhile = this.pending
    this.pending = []
    if (this.topics.size === 0) return
    if (fresh) this.adopt(fresh, meanwhile)
    if (this.seedAgain) {
      this.seedAgain = false
      void this.seed()
    }
  }

  private adopt(fresh: BarTuple[], meanwhile: { t: number; price: number; size: number }[]): void {
    const old = new Map(this.bars.map((b) => [b[0], b]))
    const first = !this.seeded
    this.seeded = true
    for (const b of fresh) this.upsert(b)
    const newest = fresh[fresh.length - 1]
    if (newest && newest[0] + tfSeconds(this.tf) > this.edge) {
      // The answer already holds the trades made before it was sent, so only highs, lows and the last price
      // are taken from the ones that came in while it was on its way. Counting their volume would double it.
      const mine = meanwhile.filter((x) => x.t === newest[0]).map((x) => x.price)
      this.upsert([
        newest[0],
        newest[1],
        Math.max(newest[2], ...mine),
        Math.min(newest[3], ...mine),
        mine[mine.length - 1] ?? newest[4],
        Math.max(newest[5], old.get(newest[0])?.[5] ?? 0),
      ])
    }
    if (first) {
      // Until now trades were only collected; the ones of a bar that began since are still to be counted.
      for (const x of meanwhile) if (!newest || x.t > newest[0]) this.apply(x.t, x.price, x.size)
      return this.announce(true)
    }
    for (const tf of this.topics.keys()) {
      const changed = this.bars.filter((b) => !same(old.get(b[0]), b)).map((b) => bucketStart(b[0], tf))
      for (const at of new Set(changed)) this.emitAt(tf, at)
    }
  }
}

const same = (a: BarTuple | undefined, b: BarTuple): boolean => !!a && a.every((x, i) => x === b[i])

interface Quoted {
  sinks: Set<Sink>
  paced: Paced
  last: object | null
}

interface Live {
  feed: Feed
  state: FeedState
  series: Map<string, BaseSeries>
  quotes: Map<string, Quoted>
}

/** Shares exchange subscriptions between every DirectSocket on the page and serves candle pages. */
export class Engine {
  private readonly feeds = new Map<string, Live>()
  private readonly everyone = new Set<Sink>()
  /** Exchange time minus this device's, from the last trade. */
  private skew = 0
  private clock: ReturnType<typeof setInterval> | undefined

  constructor(feeds: readonly Feed[]) {
    for (const feed of feeds) {
      const live: Live = { feed, state: 'idle', series: new Map(), quotes: new Map() }
      this.feeds.set(feed.id, live)
      const of = (native: string) => [...live.series.values()].filter((s) => s.native === native)
      feed.start({
        bar: (native, tf, bar) => live.series.get(`${native}|${tf}`)?.onBar(bar),
        trade: (native, time, price, size) => {
          this.skew = time - Date.now() / 1000
          for (const s of of(native)) s.onTrade(time, price, size)
        },
        quote: (native, last, open24h) => {
          const q = live.quotes.get(native)
          if (!q) return
          q.last = { type: 'quote', symbol: `${feed.id}:${native}`, last, open24h }
          q.paced.push()
        },
        state: (state) => this.setState(live, state),
        ready: (native) => {
          for (const s of of(native)) void s.seed()
        },
        reconnected: () => this.resync(live),
        missed: (native) => {
          for (const s of of(native)) s.gap()
        },
        refused: (native, message) => {
          for (const s of of(native)) s.tell(() => ({ type: 'error', message }))
        },
      })
    }
  }

  private setState(live: Live, state: FeedState): void {
    if (live.state === state) return
    live.state = state
    for (const sink of this.everyone) sink({ type: 'status', provider: live.feed.id, state })
  }

  private resync(live: Live): void {
    // Give the subscriptions a moment, so that nothing falls between the refetch and the live data.
    setTimeout(() => {
      for (const s of live.series.values()) s.tell((tf) => ({ type: 'resync', symbol: s.symbol, tf }))
    }, 700)
  }

  providers(): ProviderInfo[] {
    return [...this.feeds.values()].map(({ feed: { id, name, notes }, state }) => ({
      id,
      name,
      notes,
      status: state,
      hours: 'always',
      volume: 'exchange',
      keys: null,
    }))
  }

  attach(sink: Sink): () => void {
    this.everyone.add(sink)
    return () => {
      this.everyone.delete(sink)
      this.setQuotes(sink, [])
      for (const live of this.feeds.values())
        for (const s of live.series.values()) for (const tf of [...s.topics.keys()]) this.leave(live, s, tf, sink)
    }
  }

  private resolve(symbol: string): { live: Live; native: string } {
    const cut = symbol.indexOf(':')
    const live = this.feeds.get(symbol.slice(0, cut))
    const native = symbol.slice(cut + 1)
    if (cut < 1 || !live) throw new DirectError(404, 'This data source is not available here.')
    if (!/^[A-Za-z0-9][A-Za-z0-9._/-]{0,31}$/.test(native) || native.includes('..'))
      throw new DirectError(400, 'That is not a valid symbol.')
    return { live, native }
  }

  subscribe(sink: Sink, symbol: string, tf: string): void {
    if (!isTimeframe(tf)) throw new DirectError(400, 'That is not a valid timeframe.')
    const { live, native } = this.resolve(symbol)
    const base = baseOf(tf, live.feed.native)
    const key = `${native}|${base}`
    let s = live.series.get(key)
    const known = !!s
    if (!s) live.series.set(key, (s = new BaseSeries(live.feed, native, base)))
    let topic = s.topics.get(tf)
    if (!topic) {
      const series = s
      const sinks = new Set<Sink>()
      const paced = new Paced(
        BAR_PACE_MS,
        () => series.message(tf),
        (msg) => {
          for (const to of sinks) to(msg)
        },
      )
      topic = { sinks, paced, linger: undefined }
      s.topics.set(tf, topic)
    }
    clearTimeout(topic.linger)
    topic.linger = undefined
    topic.sinks.add(sink)
    if (live.feed.notice) sink({ type: 'notice', symbol, message: live.feed.notice })
    const now = s.message(tf)
    if (now) sink(now)
    // A new base timeframe of a product whose trades already flow gets no `ready` of its own.
    if (!known && live.feed.live === 'trades' && [...live.series.values()].some((x) => x !== s && x.native === native))
      void s.seed()
    this.push(live)
  }

  unsubscribe(sink: Sink, symbol: string, tf: string): void {
    if (!isTimeframe(tf)) return
    const { live, native } = this.resolve(symbol)
    const s = live.series.get(`${native}|${baseOf(tf, live.feed.native)}`)
    if (s) this.leave(live, s, tf, sink)
  }

  private leave(live: Live, s: BaseSeries, tf: Timeframe, sink: Sink): void {
    const topic = s.topics.get(tf)
    if (!topic?.sinks.delete(sink) || topic.sinks.size > 0) return
    clearTimeout(topic.linger)
    topic.linger = setTimeout(() => {
      topic.paced.stop()
      s.topics.delete(tf)
      if (s.topics.size === 0) {
        s.dispose()
        live.series.delete(`${s.native}|${s.tf}`)
      }
      this.push(live)
    }, LINGER_MS)
  }

  setQuotes(sink: Sink, symbols: readonly string[]): void {
    const wanted = new Set(symbols)
    for (const live of this.feeds.values()) {
      for (const [native, q] of live.quotes) {
        if (wanted.has(`${live.feed.id}:${native}`)) continue
        q.sinks.delete(sink)
        if (q.sinks.size > 0) continue
        q.paced.stop()
        live.quotes.delete(native)
      }
    }
    for (const symbol of wanted) {
      let found
      try {
        found = this.resolve(symbol)
      } catch {
        continue
      }
      const { live, native } = found
      let q = live.quotes.get(native)
      if (!q) {
        const sinks = new Set<Sink>()
        const entry: Quoted = {
          sinks,
          last: null,
          paced: new Paced(
            QUOTE_PACE_MS,
            () => entry.last,
            (msg) => {
              for (const to of sinks) to(msg)
            },
          ),
        }
        live.quotes.set(native, (q = entry))
      }
      q.sinks.add(sink)
      if (q.last) sink(q.last)
    }
    for (const live of this.feeds.values()) this.push(live)
  }

  private push(live: Live): void {
    const bars = new Map<string, Set<Timeframe>>()
    for (const s of live.series.values()) bars.set(s.native, (bars.get(s.native) ?? new Set()).add(s.tf))
    live.feed.want({ bars, quotes: new Set(live.quotes.keys()) })
    const busy = [...this.feeds.values()].some((l) => l.series.size > 0)
    if (busy && !this.clock) this.clock = setInterval(() => this.tick(), 500)
    if (!busy && this.clock) {
      clearInterval(this.clock)
      this.clock = undefined
    }
  }

  /** Closes bars of quiet markets. A little late, so that the last trades of a bar still get in. */
  private tick(): void {
    const t = Date.now() / 1000 + this.skew - 1.5
    for (const live of this.feeds.values()) for (const s of live.series.values()) s.closeBefore(t)
  }

  async candles(symbol: string, tf: string, before: number | null, limit: number): Promise<CandlesResponse> {
    if (!isTimeframe(tf)) throw new DirectError(400, 'That is not a valid timeframe.')
    const { live, native } = this.resolve(symbol)
    const base = baseOf(tf, live.feed.native)
    const ratio = tfSeconds(tf) / tfSeconds(base)
    const edge = before === null ? null : bucketCeil(before, tf)
    const page = await live.feed.history(native, base, edge, limit * ratio + (ratio > 1 ? ratio : 0))
    let bars = aggregate(orderBars(page.bars), tf)
    // The oldest bar would be built from part of its base bars.
    if (bars[0] && page.from > bars[0][0]) bars.shift()
    const cut = bars.length > limit
    if (cut) bars = bars.slice(-limit)
    if (before === null) {
      const forming = live.series.get(`${native}|${base}`)?.current(tf)
      const last = bars[bars.length - 1]
      // Whichever holds more volume saw more trades.
      if (forming && last && forming[0] === last[0] && forming[5] >= last[5]) bars[bars.length - 1] = forming
    }
    return { symbol, tf, bars, more: cut || !page.end }
  }
}
