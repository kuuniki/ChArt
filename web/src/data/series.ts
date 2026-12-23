import { signal, type ReadonlySignal } from '@preact/signals'
import { applyLive, cleanBars, isBar, mergeOlder, mergeRecent } from '../lib/bars'
import { tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple, CandlesResponse } from '../lib/types'
import { ApiError } from './api'

const FIRST_PAGE = 500
const OLDER_PAGE = 1000
/** As many as the server gives at once. */
const LARGE_PAGE = 1500
/** More would make every indicator slow on a phone. */
export const MOST_BARS = 20000
const LINGER_MS = 30000
const HOLE_REFETCH_MS = 30000

export interface SeriesFeed {
  candles(symbol: string, tf: Timeframe, before: number | null, limit: number): Promise<CandlesResponse>
  subscribe(symbol: string, tf: Timeframe): void
  unsubscribe(symbol: string, tf: Timeframe): void
}

export interface SeriesListener {
  /** Bars from this time onwards changed. */
  onChange(from: number): void
  /** Older bars were added in front, or everything was replaced. */
  onRebuild(reason: 'prepend' | 'replace'): void
}

export type LoadState = 'loading' | 'ready' | 'error'
export type OlderState = 'idle' | 'loading' | 'error' | 'end'

/** What a chart needs to know about its bars. The bars of a replay stop at the moment that is replayed. */
export interface BarSource {
  readonly symbol: string
  readonly tf: Timeframe
  readonly bars: readonly BarTuple[]
  readonly state: ReadonlySignal<LoadState>
  readonly older: ReadonlySignal<OlderState>
  readonly error: string
  readonly needsKeys: boolean
  readonly partialFrom: number
  readonly partial: ReadonlySignal<boolean>
  listen(l: SeriesListener): () => void
  refresh(): Promise<void>
  loadOlder(): Promise<void>
  ensure(count: number): void
  reach(time: number): Promise<Reach>
}

/** `far`: more bars than a chart can hold. `start`: the history does not go back that far. */
export type Reach = 'there' | 'start' | 'far' | 'failed'

/** Bars of one symbol and timeframe, shared by every chart that shows them. */
export class Series implements BarSource {
  readonly symbol: string
  readonly tf: Timeframe
  bars: BarTuple[] = []
  readonly state = signal<LoadState>('loading')
  readonly older = signal<OlderState>('idle')
  error = ''
  /** The source needs keys before it can answer. */
  needsKeys = false
  /** Volume from this bar on is not all of the market's. */
  partialFrom = Infinity
  readonly partial = signal(false)
  users = 0
  private readonly feed: SeriesFeed
  private readonly listeners = new Set<SeriesListener>()
  private readonly duringFetch = new Map<number, [bar: BarTuple, partial: boolean]>()
  private fetching: Promise<void> | null = null
  private again = false
  private lastHoleFetch = 0
  private want = 0
  private generation = 0
  private pending: Promise<void> | null = null

  constructor(symbol: string, tf: Timeframe, feed: SeriesFeed) {
    this.symbol = symbol
    this.tf = tf
    this.feed = feed
  }

  listen(l: SeriesListener): () => void {
    this.listeners.add(l)
    return () => this.listeners.delete(l)
  }

  refresh(): Promise<void> {
    if (this.fetching) {
      this.again = true
      return this.fetching
    }
    if (this.bars.length === 0) this.state.value = 'loading'
    this.fetching = this.fetchRecent().finally(() => {
      this.fetching = null
      if (this.again) {
        this.again = false
        if (this.users > 0) void this.refresh()
      }
    })
    return this.fetching
  }

  private async fetchRecent(): Promise<void> {
    this.duringFetch.clear()
    try {
      const page = await this.feed.candles(this.symbol, this.tf, null, FIRST_PAGE)
      const recent = cleanBars(page.bars)
      const merged = mergeRecent(this.bars, recent)
      const first = this.bars.length === 0
      this.bars = merged.bars
      // A live bar that arrived while the request was under way is newer than the reply.
      const from = page.partial_from ?? Infinity
      // A page that is partial from its first bar says nothing about the bars before it.
      this.setPartial(recent[0] && from <= recent[0][0] ? Math.min(from, this.partialFrom) : from)
      for (const [bar, partial] of this.duringFetch.values()) this.take(bar, partial)
      if (merged.replaced) {
        this.generation++
        this.older.value = page.more ? 'idle' : 'end'
      }
      this.state.value = 'ready'
      if (first || merged.replaced) this.emitRebuild('replace')
      else if (recent[0]) this.emitChange(recent[0][0])
      void this.fill()
    } catch (error) {
      this.error = error instanceof Error ? error.message : 'Something went wrong.'
      this.needsKeys = error instanceof ApiError && error.status === 424
      // Bars already on screen stay; the feed notice covers the rest.
      if (this.bars.length === 0) this.state.value = 'error'
    } finally {
      this.duringFetch.clear()
    }
  }

  /** One page further back. Asking again while it is under way waits for the same page. */
  loadOlder(count = OLDER_PAGE): Promise<void> {
    this.pending ??= this.fetchOlder(count).finally(() => {
      this.pending = null
    })
    return this.pending
  }

  /** Loads older bars until the one at `time` is here. */
  async reach(time: number): Promise<Reach> {
    if (this.state.peek() !== 'ready') await this.refresh()
    for (;;) {
      const first = this.bars[0]
      if (!first) return 'failed'
      if (first[0] <= time) return 'there'
      if (this.older.peek() === 'end') return 'start'
      if (this.bars.length + (first[0] - time) / tfSeconds(this.tf) > MOST_BARS) return 'far'
      await this.loadOlder(LARGE_PAGE)
      if (this.older.peek() === 'error') return 'failed'
    }
  }

  private async fetchOlder(count: number): Promise<void> {
    const first = this.bars[0]
    if (!first || this.older.value === 'end') return
    this.older.value = 'loading'
    const generation = this.generation
    try {
      const page = await this.feed.candles(this.symbol, this.tf, first[0], count)
      if (generation !== this.generation) return
      const older = cleanBars(page.bars)
      const before = this.bars.length
      this.bars = mergeOlder(this.bars, older)
      const added = this.bars.length - before
      if (page.partial_from !== undefined) this.setPartial(Math.min(page.partial_from, this.partialFrom))
      // Nothing new, yet more promised: stop asking until the person retries, or this would spin.
      this.older.value = !page.more ? 'end' : added === 0 ? 'error' : 'idle'
      if (added > 0) this.emitRebuild('prepend')
    } catch {
      if (generation === this.generation) this.older.value = 'error'
    }
  }

  /** Loads older bars until there are at least `count`, for indicators that need a run-up. */
  ensure(count: number): void {
    this.want = Math.max(this.want, count)
    void this.fill()
  }

  private async fill(): Promise<void> {
    while (
      this.users > 0 &&
      this.state.peek() === 'ready' &&
      this.bars.length < this.want &&
      this.older.peek() === 'idle'
    )
      await this.loadOlder()
  }

  live(raw: unknown, partial = false): void {
    if (!isBar(raw)) return
    if (this.fetching) this.duringFetch.set(raw[0], [raw, partial])
    if (this.state.value !== 'ready') return
    const last = this.bars[this.bars.length - 1]
    if (!this.take(raw, partial)) return
    this.emitChange(raw[0])
    // Quiet markets skip bars for real, so a jump is only a hint that something was missed.
    if (last && raw[0] - last[0] > tfSeconds(this.tf) && Date.now() - this.lastHoleFetch > HOLE_REFETCH_MS) {
      this.lastHoleFetch = Date.now()
      void this.refresh()
    }
  }

  private take(bar: BarTuple, partial: boolean): boolean {
    const index = applyLive(this.bars, bar)
    if (index < 0) return false
    if (partial) this.setPartial(Math.min(bar[0], this.partialFrom))
    // Later the full volume arrives, oldest bar first.
    else if (bar[0] >= this.partialFrom) this.setPartial(this.bars[index + 1]?.[0] ?? Infinity)
    return true
  }

  private setPartial(from: number): void {
    this.partialFrom = from
    this.partial.value = from !== Infinity
  }

  private emitChange(from: number): void {
    for (const l of this.listeners) l.onChange(from)
  }

  private emitRebuild(reason: 'prepend' | 'replace'): void {
    for (const l of this.listeners) l.onRebuild(reason)
  }
}

export class SeriesPool {
  private readonly items = new Map<string, Series>()
  private readonly lingering = new Map<string, ReturnType<typeof setTimeout>>()
  private readonly feed: SeriesFeed

  constructor(feed: SeriesFeed) {
    this.feed = feed
  }

  acquire(symbol: string, tf: Timeframe): Series {
    const key = `${symbol}|${tf}`
    let s = this.items.get(key)
    const timer = this.lingering.get(key)
    if (timer !== undefined) {
      clearTimeout(timer)
      this.lingering.delete(key)
    }
    if (!s) {
      s = new Series(symbol, tf, this.feed)
      this.items.set(key, s)
      this.feed.subscribe(symbol, tf)
      void s.refresh()
    }
    s.users++
    return s
  }

  release(s: Series): void {
    s.users--
    if (s.users > 0) return
    const key = `${s.symbol}|${s.tf}`
    this.lingering.set(
      key,
      setTimeout(() => {
        this.lingering.delete(key)
        this.items.delete(key)
        this.feed.unsubscribe(s.symbol, s.tf)
      }, LINGER_MS),
    )
  }

  get(symbol: string, tf: string): Series | undefined {
    return this.items.get(`${symbol}|${tf}`)
  }

  refreshAll(): void {
    for (const s of this.items.values()) if (s.users > 0) void s.refresh()
  }
}
