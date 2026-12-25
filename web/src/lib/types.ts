export type BarTuple = [t: number, o: number, h: number, l: number, c: number, v: number]

export interface SymbolInfo {
  id: string
  provider: string
  base: string
  quote: string
  name: string
  tick: number
  kind: string
  /** What traded in the last 24 hours, in units of the base. Missing when the source does not say. */
  volume?: number
  /** The market of the same base that trades at least twenty times as much, when there is one. Set by the search. */
  busier?: string
}

export type FeedState = 'live' | 'connecting' | 'down' | 'idle'

/** Which calendar a source follows. This also tells the three kinds of markets apart. */
export type Hours = 'always' | 'us_stocks' | 'forex'

export interface ProviderInfo {
  id: string
  name: string
  notes: string
  status: FeedState
  /** Why the source is not live, when it knows. */
  message?: string
  hours: Hours
  /** Traded amounts, amounts that are complete only after a while, or a count of price changes. */
  volume: 'exchange' | 'delayed' | 'ticks'
  /** Null when no keys are needed, otherwise whether they are saved. */
  keys: boolean | null
}

/** Date of the daily bar, open and close. */
export type Session = [day: number, open: number, close: number]

export interface MarketHours {
  us_stocks: Session[]
  us_extended: Session[]
  forex: Session[]
}

export interface KeyField {
  id: string
  label: string
  help: string
  secret: boolean
  required: boolean
}

export interface KeyForm {
  provider: string
  name: string
  fields: KeyField[]
  url: string
  steps: string[]
  configured: boolean
  saved_at: number | null
}

export interface KeyReport {
  ok: boolean
  message: string
}

export interface CandlesResponse {
  symbol: string
  tf: string
  bars: BarTuple[]
  more: boolean
  /** From this bar on, the volume is not all of the market's. */
  partial_from?: number
}

export interface Stored {
  rev: number
  value: unknown
}

export interface Backup {
  /** When it was made, which also names it. */
  made: number
  size: number
}
