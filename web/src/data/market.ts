import { batch, signal, type Signal } from '@preact/signals'
import { isBar } from '../lib/bars'
import { onFrame } from '../lib/frame'
import type { FeedState, Hours, MarketHours, ProviderInfo, Session, SymbolInfo } from '../lib/types'
import { api } from './api'
import { SeriesPool } from './series'
import { socket } from './socket'

export const pool = new SeriesPool({
  candles: (symbol, tf, before, limit) => api.candles(symbol, tf, before, limit),
  subscribe: (symbol, tf) => socket.subscribe(symbol, tf),
  unsubscribe: (symbol, tf) => socket.unsubscribe(symbol, tf),
})

export interface Quote {
  last: number
  open24h: number | null
}

const quotes = new Map<string, Signal<Quote | null>>()
const freshQuotes = new Map<string, Quote>()

export function quoteOf(symbol: string): Signal<Quote | null> {
  let q = quotes.get(symbol)
  if (!q) quotes.set(symbol, (q = signal<Quote | null>(null)))
  return q
}

function applyQuotes(): void {
  batch(() => {
    for (const [symbol, q] of freshQuotes) quoteOf(symbol).value = q
  })
  freshQuotes.clear()
}

const PROVIDER_CACHE = 'wickit.providers'
function cached<T>(key: string): T[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(key) ?? '[]')
    return Array.isArray(list) ? (list as T[]) : []
  } catch {
    return []
  }
}

/** What the server said last time, until it answers: names and trading hours hardly ever change. */
export const providers = signal<ProviderInfo[]>(
  cached<ProviderInfo>(PROVIDER_CACHE).map((p) => ({ ...p, status: 'idle' })),
)
export const providersError = signal('')
const sessions = signal<MarketHours | null>(null)
let hoursLoaded = 0

export async function loadProviders(): Promise<void> {
  try {
    providers.value = await api.providers()
    providersError.value = ''
    try {
      localStorage.setItem(PROVIDER_CACHE, JSON.stringify(providers.value))
    } catch {
      // Only a cache.
    }
    void loadHours()
  } catch (error) {
    providersError.value = error instanceof Error ? error.message : 'Data sources could not be loaded.'
  }
}

export const providerOf = (symbol: string): string => symbol.slice(0, symbol.indexOf(':'))
export const providerName = (id: string): string =>
  providers.value.find((p) => p.id === id)?.name ?? id.charAt(0).toUpperCase() + id.slice(1)

/** Holidays and short days come from the exchange, so the list is fetched again from time to time. */
async function loadHours(): Promise<void> {
  if (providers.value.every((p) => p.hours === 'always')) return
  try {
    sessions.value = await api.hours()
    hoursLoaded = Date.now()
  } catch {
    // The countdown stays empty; prices matter more than this.
  }
}

export function refreshHours(): void {
  if (hoursLoaded && Date.now() - hoursLoaded > 6 * 3600_000) {
    hoursLoaded = Date.now()
    void loadHours()
  }
}

const sourceOf = (symbol: string): ProviderInfo | undefined => providers.value.find((p) => p.id === providerOf(symbol))
export const hoursOf = (symbol: string): Hours => sourceOf(symbol)?.hours ?? 'always'
export const countsTicks = (symbol: string): boolean => sourceOf(symbol)?.volume === 'ticks'

/** Null: open around the clock. Undefined: not known yet. */
export function sessionsOf(symbol: string, extended: boolean): Session[] | null | undefined {
  const hours = hoursOf(symbol)
  if (hours === 'always') return null
  return sessions.value?.[hours === 'us_stocks' && extended ? 'us_extended' : hours]
}

const EXTENDED = '_EXT'
/** The id under which the server knows a symbol with trading before and after regular hours. */
export const feedId = (symbol: string, extended: boolean): string =>
  extended && hoursOf(symbol) === 'us_stocks' ? symbol + EXTENDED : symbol
export const plainId = (id: string): string => (id.endsWith(EXTENDED) ? id.slice(0, -EXTENDED.length) : id)

const notices = new Map<string, Signal<string>>()
/** What the source has to say about one symbol, such as a limit of the free plan. */
export function noticeOf(id: string): Signal<string> {
  let n = notices.get(id)
  if (!n) notices.set(id, (n = signal('')))
  return n
}

/** After keys were added or removed, everything from that source may look different. */
export async function sourcesChanged(): Promise<void> {
  asked.clear()
  renewed.clear()
  await loadProviders()
  pool.refreshAll()
}

const INFO_CACHE = 'wickit.symbols'
const infos = new Map<string, Signal<SymbolInfo | null>>()
const asked = new Set<string>()

export function infoOf(id: string): Signal<SymbolInfo | null> {
  let s = infos.get(id)
  if (!s) infos.set(id, (s = signal<SymbolInfo | null>(null)))
  if (!s.value && !asked.has(id)) {
    asked.add(id)
    void lookUp(id)
  }
  return s
}

const renewed = new Set<string>()
/** How much a market trades changes over time, so what is remembered of a symbol is asked for again once per visit. */
export function renewInfo(id: string): void {
  if (renewed.has(id)) return
  renewed.add(id)
  // A symbol that is not known yet is being looked up already.
  if (infos.get(id)?.peek()) void lookUp(id)
}

export function rememberSymbols(list: readonly SymbolInfo[]): void {
  for (const info of list) {
    const s = infos.get(info.id)
    if (s) s.value = info
    else infos.set(info.id, signal<SymbolInfo | null>(info))
  }
}

export function keepSymbols(ids: readonly string[]): void {
  try {
    const known = ids.map((id) => infos.get(id)?.value).filter(Boolean)
    localStorage.setItem(INFO_CACHE, JSON.stringify(known))
  } catch {
    // Only a cache.
  }
}

async function lookUp(id: string): Promise<void> {
  const native = id.slice(id.indexOf(':') + 1)
  try {
    for (const q of new Set([native, native.split(/[-/_]/)[0]!])) {
      const found = await api.symbols(q, 200)
      const hit = found.find((x) => x.id === id)
      if (hit) return rememberSymbols([hit])
    }
  } catch {
    asked.delete(id)
  }
}

export function startMarket(onState: (key: string, rev: number) => void, onConnected: () => void): void {
  rememberSymbols(cached<SymbolInfo>(INFO_CACHE))
  let connectedBefore = false
  const started = Date.now()
  socket.onMessage((msg) => {
    if (msg.type === 'bar') {
      pool.get(msg.symbol, msg.tf)?.live(msg.bar, msg.partial === true)
      // Quotes arrive every few seconds, bars several times a second. The list must not trail the chart beside it.
      const quote = freshQuotes.get(msg.symbol) ?? quoteOf(msg.symbol).peek()
      if (quote && !msg.closed && isBar(msg.bar) && quote.last !== msg.bar[4]) {
        freshQuotes.set(msg.symbol, { ...quote, last: msg.bar[4] })
        onFrame(applyQuotes)
      }
    } else if (msg.type === 'quote') {
      freshQuotes.set(msg.symbol, { last: msg.last, open24h: msg.open24h })
      onFrame(applyQuotes)
    } else if (msg.type === 'resync') void pool.get(msg.symbol, msg.tf)?.refresh()
    else if (msg.type === 'state') onState(msg.key, msg.rev)
    else if (msg.type === 'status') {
      providers.value = providers.value.map((p) => {
        if (p.id !== msg.provider) return p
        const { message: _, ...rest } = p
        return { ...rest, status: msg.state as FeedState, ...(msg.message ? { message: msg.message } : {}) }
      })
    } else if (msg.type === 'notice') noticeOf(msg.symbol).value = msg.message ?? ''
  })
  socket.onOpen(() => {
    void loadProviders()
    // The first connection usually races the first page load, which is already fresh.
    if (connectedBefore || Date.now() - started > 3000) pool.refreshAll()
    connectedBefore = true
    onConnected()
  })
  socket.start()
}
