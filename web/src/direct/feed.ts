import type { Timeframe } from '../lib/timeframe'
import type { BarTuple, FeedState, SymbolInfo } from '../lib/types'

export interface HistoryPage {
  /** Ascending. Nothing is missing from `from` onwards: an absent interval had no trades. */
  bars: BarTuple[]
  from: number
  /** True when nothing older than `from` can be had. */
  end: boolean
}

export interface FeedEvents {
  /** Authoritative state of a native bar. */
  bar(native: string, tf: Timeframe, bar: BarTuple): void
  trade(native: string, time: number, price: number, size: number): void
  quote(native: string, last: number, open24h: number | null): void
  state(state: FeedState): void
  /** Live trades flow from now on (for the first time, or again after a break): fetch the forming bars. */
  ready(native: string): void
  /** A lost connection is back. */
  reconnected(): void
  /** Some trades were lost on the way. */
  missed(native: string): void
  refused(native: string, message: string): void
}

/** What live data is wanted: base timeframes per native symbol, and quotes. */
export interface Wanted {
  bars: ReadonlyMap<string, ReadonlySet<Timeframe>>
  quotes: ReadonlySet<string>
}

/** Mirrors the server's `Provider` trait. */
export interface Feed {
  readonly id: string
  readonly name: string
  readonly notes: string
  /** Said on every chart of this source, when its prices are not what the symbol alone would make one think. */
  readonly notice?: string
  readonly native: readonly Timeframe[]
  /** `trades`: the engine builds forming bars and corrects them over REST. `bars`: the exchange sends them. */
  readonly live: 'trades' | 'bars'
  symbols(): Promise<SymbolInfo[]>
  /** The newest `need` or so bars that open before `before` (a boundary), or up to now when null. */
  history(native: string, tf: Timeframe, before: number | null, need: number): Promise<HistoryPage>
  /** The last few bars including the forming one, straight from the exchange. */
  recent(native: string, tf: Timeframe, count: number): Promise<BarTuple[]>
  start(events: FeedEvents): void
  want(wanted: Wanted): void
}
