import type { SymbolInfo } from '../lib/types'
import type { ChunkStore } from './chunks'
import type { Feed } from './feed'
import { isNamed } from './names'

const FRESH_MS = 6 * 3600 * 1000
/** A list that came without volumes is asked for again sooner. */
const BARE_MS = 10 * 60 * 1000
const RETRY_MS = 15000
/** Lists saved by an older version know no volumes and are fetched again. */
const FORM = 2
const QUOTES = ['USD', 'USDT', 'EUR', 'USDC', 'GBP', 'BTC', 'ETH']
/** What each tab of the search holds. A contract on a share belongs with the shares, whatever hours its source keeps. */
const SHARES = ['stock', 'etf', 'index']
const MARKETS: Record<string, readonly string[]> = {
  always: ['crypto'],
  us_stocks: SHARES,
  forex: ['forex', 'commodity'],
}
const POPULAR = ['BTC', 'ETH', 'SOL', 'XRP', 'DOGE', 'ADA', 'LINK', 'AVAX', 'LTC', 'SUI', 'XLM', 'HBAR', 'DOT', 'UNI']

const flat = (s: string): string => s.toUpperCase().replace(/[^A-Z0-9]/g, '')

/** A coin or a currency whose name is in the table. A share can have the letters of a coin. */
const known = (s: SymbolInfo): boolean => (s.kind === 'crypto' || s.kind === 'forex') && isNamed(s.base)

/** Lower is better; null means no match. */
function score(s: SymbolInfo, words: readonly string[], whole: string): number | null {
  const base = s.base.toUpperCase()
  const pair = flat(s.base + s.quote)
  const name = s.name.toUpperCase()
  if (!whole) {
    const i = POPULAR.indexOf(base)
    return i < 0 ? 1000 : i
  }
  if (base === whole) return 0
  if (pair === whole || flat(s.id) === whole) return 1
  if (pair.startsWith(whole)) return 2
  if (flat(name) === whole) return 0
  // Several words must all match something, so "eth kraken" and "btc eur" work. A whole word of the name
  // beats the start of one: "nasdaq" means the index before a fund called after it.
  const parts = name.split(/[^A-Z0-9]+/)
  let worst = 0
  for (const w of words) {
    const f = flat(w)
    const rank =
      base === f || s.quote.toUpperCase() === f || s.provider.toUpperCase() === f
        ? 1
        : base.startsWith(f)
          ? 3
          : parts.includes(f)
            ? 4
            : parts.some((part) => part.startsWith(f))
              ? 5
              : base.includes(f) || name.includes(w)
                ? 6
                : null
    if (rank === null) return null
    worst = Math.max(worst, rank)
  }
  return worst
}

/** A market counts as quiet next to one that trades this many times as much. */
const FAR_BUSIER = 20
const DOLLARS = new Set(['USD', 'USDT', 'USDC'])
/**
 * What a base stands for. The same letters can be a coin, a share and a metal: Seagate's STX is no market
 * of the coin STX.
 */
const sortOf = (s: SymbolInfo): string => (SHARES.includes(s.kind) ? 'share' : s.kind === 'commodity' ? 'metal' : 'money')
const baseOf = (s: SymbolInfo): string => `${s.base}|${sortOf(s)}`
/** Markets that show the same price: one base, paid for in the same money or in any kind of dollar. */
const alike = (s: SymbolInfo): string => `${baseOf(s)}|${DOLLARS.has(s.quote) ? 'USD' : s.quote}`
const quoteRank = (s: SymbolInfo): number => (QUOTES.includes(s.quote) ? QUOTES.indexOf(s.quote) : QUOTES.length)

/** The `volume` of a symbol from what an exchange sent, or nothing when it did not say. */
export function volumeOf(raw: unknown): { volume?: number } {
  // An empty text would count as zero.
  const v = typeof raw === 'number' ? raw : typeof raw === 'string' && raw.trim() ? Number(raw) : NaN
  return Number.isFinite(v) && v >= 0 ? { volume: v } : {}
}

interface Seat {
  /** How good the quote of the seat is: dollars first. */
  rank: number
  /** Where the seat stood in the list. */
  at: number
}

/**
 * Who trades most. The markets of one base whose volume is known swap seats among themselves: the busiest
 * takes the best one. A market with no volume keeps its seat, so a list without volumes keeps its order,
 * and a share does not end up behind a coin that has its letters. So does a market paid for in money that
 * is not in `QUOTES`: an exchange's own new coin, traded without fees for a while, would come before the dollar.
 */
function busy(all: readonly SymbolInfo[]): { seat: Map<SymbolInfo, Seat>; top: Map<string, SymbolInfo> } {
  const bases = new Map<string, { s: SymbolInfo; rank: number; at: number }[]>()
  const top = new Map<string, SymbolInfo>()
  all.forEach((s, at) => {
    const market = { s, rank: quoteRank(s), at }
    const group = bases.get(baseOf(s))
    if (group) group.push(market)
    else bases.set(baseOf(s), [market])
    if (s.volume === undefined) return
    const best = top.get(alike(s))
    if (!best || s.volume > best.volume!) top.set(alike(s), s)
  })
  const seat = new Map<SymbolInfo, Seat>()
  for (const group of bases.values()) {
    group.sort((a, b) => a.rank - b.rank || a.at - b.at)
    for (const { s, rank, at } of group) seat.set(s, { rank, at })
    const known = group.filter((m) => m.s.volume !== undefined && m.rank < QUOTES.length)
    // Equal volumes keep the order of the seats.
    const byTrade = [...known].sort((a, b) => b.s.volume! - a.s.volume!)
    byTrade.forEach(({ s }, k) => seat.set(s, { rank: known[k]!.rank, at: known[k]!.at }))
  }
  return { seat, top }
}

function busierThan(s: SymbolInfo, top: ReadonlyMap<string, SymbolInfo>): SymbolInfo | undefined {
  if (s.volume === undefined) return undefined
  const best = top.get(alike(s))
  return best && best !== s && best.volume! > 0 && best.volume! >= FAR_BUSIER * s.volume ? best : undefined
}

export function search(all: readonly SymbolInfo[], q: string, limit: number): SymbolInfo[] {
  const text = q.trim().toUpperCase()
  const words = text.split(/[\s/:_-]+/).filter(Boolean)
  const whole = flat(text)
  if (text && !whole) return []
  const { seat, top } = busy(all)
  const hits = all
    .flatMap((s) => {
      const hit = score(s, words, whole)
      if (hit === null) return []
      const { rank, at } = seat.get(s)!
      return [{ s, at, hit, key: hit * 100 + (known(s) ? 0 : 50) + rank }]
    })
    // With nothing typed, a list stays in the order its exchange gave it. A short name says nothing then.
    .sort((a, b) => a.key - b.key || (whole ? a.s.base.length - b.s.base.length : 0) || a.at - b.at)
  // Whoever types a quiet market by its name, as "ETHUSDT", gets to see the busy one right after it.
  const first = hits[0]
  const better = first && busierThan(first.s, top)
  if (better && !hits.slice(0, limit).some((h) => h.s === better)) {
    let at = 1
    while (hits[at]?.hit === first.hit && hits[at]?.s.base === first.s.base) at++
    hits.splice(at, 0, { ...first, s: better })
  }
  return hits.slice(0, limit).map(({ s }) => {
    const busier = busierThan(s, top)?.id
    return busier ? { ...s, busier } : s
  })
}

interface Held {
  at: number
  form: number
  /** The list came without its volumes. */
  bare?: boolean
  list: SymbolInfo[]
}

/** The volumes are a request of their own, which can fail alone. Until it works again, the ones known before do. */
function keep(list: SymbolInfo[], before: Held | undefined): Held {
  const bare = !list.some((s) => s.volume !== undefined)
  const known = new Map(bare ? before?.list.flatMap((s) => (s.volume === undefined ? [] : [[s.id, s.volume] as const])) : [])
  const kept = known.size ? list.map((s) => (known.has(s.id) ? { ...s, volume: known.get(s.id)! } : s)) : list
  return { at: Date.now(), form: FORM, bare, list: kept }
}

/** Every exchange's list, kept on the device so that search works at once on the next visit. */
export class Catalog {
  private readonly feeds: readonly Feed[]
  private readonly store: ChunkStore
  private readonly held = new Map<string, Held>()
  private readonly loading = new Map<string, Promise<SymbolInfo[]>>()
  private readonly failedAt = new Map<string, number>()

  constructor(feeds: readonly Feed[], store: ChunkStore) {
    this.feeds = feeds
    this.store = store
  }

  private async list(feed: Feed): Promise<SymbolInfo[]> {
    const key = `symbols:${feed.id}`
    let held = this.held.get(feed.id)
    if (!held) {
      held = await this.store.getMeta<Held>(key)
      if (held && !Array.isArray(held.list)) held = undefined
      if (held) this.held.set(feed.id, held)
    }
    // A list saved by an older version knows no volumes. It only serves when no new one can be had.
    const old = held !== undefined && held.form !== FORM
    const stale = !held || old || Date.now() - held.at > (held.bare ? BARE_MS : FRESH_MS)
    const resting = Date.now() - (this.failedAt.get(feed.id) ?? 0) < RETRY_MS
    if (!stale || (held && resting)) return held!.list
    let job = this.loading.get(feed.id)
    if (!job) {
      job = feed
        .symbols()
        .then(
          (list) => {
            const fresh = keep(list, old ? undefined : held)
            this.held.set(feed.id, fresh)
            this.store.putMeta(key, fresh)
            return fresh.list
          },
          (error: unknown) => {
            this.failedAt.set(feed.id, Date.now())
            throw error
          },
        )
        .finally(() => this.loading.delete(feed.id))
      this.loading.set(feed.id, job)
      job.catch(() => {})
    }
    if (!held) return job
    const saved = held.list
    return old ? job.catch(() => saved) : saved
  }

  /** One exchange being unreachable must not empty the search. `market` is a tab of the search, as the server names them. */
  async search(q: string, limit: number, market?: string | null): Promise<SymbolInfo[]> {
    const kinds = market ? MARKETS[market] : undefined
    if (market && !kinds) return []
    const lists = await Promise.allSettled(this.feeds.map((f) => this.list(f)))
    const good = lists.flatMap((r) => (r.status === 'fulfilled' ? [r.value] : []))
    if (good.length === 0) throw (lists[0] as PromiseRejectedResult).reason
    const all = good.flat()
    return search(kinds ? all.filter((s) => kinds.includes(s.kind)) : all, q, limit)
  }
}
