export type BarTuple = [t: number, o: number, h: number, l: number, c: number, v: number]

export interface SymbolInfo {
  id: string
  provider: string
  base: string
  quote: string
  name: string
  tick: number
  kind: string
}

export type FeedState = 'live' | 'connecting' | 'down' | 'idle'

export interface ProviderInfo {
  id: string
  name: string
  notes: string | string[]
  status: FeedState
}

export interface CandlesResponse {
  symbol: string
  tf: string
  bars: BarTuple[]
  more: boolean
}

export interface Stored {
  rev: number
  value: unknown
}
