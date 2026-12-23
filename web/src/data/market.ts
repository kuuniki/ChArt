import { batch, signal, type Signal } from '@preact/signals'
import { isBar } from '../lib/bars'
import { onFrame } from '../lib/frame'
import type { FeedState, ProviderInfo, SymbolInfo } from '../lib/types'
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

export const providers = signal<ProviderInfo[]>([])
export const providersError = signal('')

export async function loadProviders(): Promise<void> {
  try {
    providers.value = await api.providers()
    providersError.value = ''
  } catch (error) {
    providersError.value = error instanceof Error ? error.message : 'Data sources could not be loaded.'
  }
}

export const providerOf = (symbol: string): string => symbol.slice(0, symbol.indexOf(':'))
export const providerName = (id: string): string =>
  providers.value.find((p) => p.id === id)?.name ?? id.charAt(0).toUpperCase() + id.slice(1)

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
  try {
    rememberSymbols(JSON.parse(localStorage.getItem(INFO_CACHE) ?? '[]') as SymbolInfo[])
  } catch {
    // Only a cache.
  }
  let connectedBefore = false
  const started = Date.now()
  socket.onMessage((msg) => {
    if (msg.type === 'bar') {
      pool.get(msg.symbol, msg.tf)?.live(msg.bar)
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
      providers.value = providers.value.map((p) =>
        p.id === msg.provider ? { ...p, status: msg.state as FeedState } : p,
      )
    }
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
