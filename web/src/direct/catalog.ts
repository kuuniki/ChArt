import type { SymbolInfo } from '../lib/types'
import type { ChunkStore } from './chunks'
import type { Feed } from './feed'
import { isNamed } from './names'

const FRESH_MS = 6 * 3600 * 1000
const RETRY_MS = 15000
const QUOTES = ['USD', 'USDT', 'EUR', 'USDC', 'GBP', 'BTC', 'ETH']
const POPULAR = ['BTC', 'ETH', 'SOL', 'XRP', 'DOGE', 'ADA', 'LINK', 'AVAX', 'LTC', 'SUI', 'XLM', 'HBAR', 'DOT', 'UNI']

const flat = (s: string): string => s.toUpperCase().replace(/[^A-Z0-9]/g, '')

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
  // Several words must all match something, so "eth kraken" and "btc eur" work.
  let worst = 0
  for (const w of words) {
    const f = flat(w)
    const rank =
      base === f || s.quote.toUpperCase() === f || s.provider.toUpperCase() === f
        ? 1
        : base.startsWith(f)
          ? 3
          : name.split(/\s+/).some((part) => part.startsWith(w))
            ? 4
            : base.includes(f) || name.includes(w)
              ? 6
              : null
    if (rank === null) return null
    worst = Math.max(worst, rank)
  }
  return worst
}

export function search(all: readonly SymbolInfo[], q: string, limit: number): SymbolInfo[] {
  const text = q.trim().toUpperCase()
  const words = text.split(/[\s/:_-]+/).filter(Boolean)
  const whole = flat(text)
  if (text && !whole) return []
  const quoteRank = (s: SymbolInfo) => (QUOTES.includes(s.quote) ? QUOTES.indexOf(s.quote) : QUOTES.length)
  return all
    .flatMap((s, i) => {
      const hit = score(s, words, whole)
      return hit === null ? [] : [{ s, i, key: hit * 100 + (isNamed(s.base) ? 0 : 50) + quoteRank(s) }]
    })
    .sort((a, b) => a.key - b.key || a.s.base.length - b.s.base.length || a.i - b.i)
    .slice(0, limit)
    .map((x) => x.s)
}

/** Every exchange's list, kept on the device so that search works at once on the next visit. */
export class Catalog {
  private readonly feeds: readonly Feed[]
  private readonly store: ChunkStore
  private readonly held = new Map<string, { at: number; list: SymbolInfo[] }>()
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
      held = await this.store.getMeta<{ at: number; list: SymbolInfo[] }>(key)
      if (held) this.held.set(feed.id, held)
    }
    const stale = !held || Date.now() - held.at > FRESH_MS
    const resting = Date.now() - (this.failedAt.get(feed.id) ?? 0) < RETRY_MS
    if (!stale || (held && resting)) return held!.list
    let job = this.loading.get(feed.id)
    if (!job) {
      job = feed
        .symbols()
        .then(
          (list) => {
            const fresh = { at: Date.now(), list }
            this.held.set(feed.id, fresh)
            this.store.putMeta(key, fresh)
            return list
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
    return held ? held.list : job
  }

  /** One exchange being unreachable must not empty the search. */
  async search(q: string, limit: number): Promise<SymbolInfo[]> {
    const lists = await Promise.allSettled(this.feeds.map((f) => this.list(f)))
    const good = lists.flatMap((r) => (r.status === 'fulfilled' ? [r.value] : []))
    if (good.length === 0) throw (lists[0] as PromiseRejectedResult).reason
    return search(good.flat(), q, limit)
  }
}
