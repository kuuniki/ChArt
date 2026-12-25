import type { BarTuple } from '../lib/types'

/**
 * Closed bars are kept in fixed blocks of this many intervals, aligned on time. It equals the most candles
 * Coinbase returns per request, so one block is one request.
 */
export const CHUNK_BARS = 300

/**
 * A stretch of one series with no unknown part: every interval that opens in [from, to) and has no bar
 * here had no trades. `from`/`to` equal the block's edges once it is complete.
 */
export interface Chunk {
  from: number
  to: number
  bars: BarTuple[]
}

interface Row {
  id: string
  from: number
  to: number
  data: Float64Array
  used: number
}

const DB = 'wickit-direct'
const MAX_ROWS = 4000
const MAX_MEMORY = 400

const pack = (bars: readonly BarTuple[]): Float64Array => {
  const out = new Float64Array(bars.length * 6)
  bars.forEach((b, i) => out.set(b, i * 6))
  return out
}
const unpack = (data: Float64Array): BarTuple[] => {
  const out: BarTuple[] = []
  for (let i = 0; i < data.length; i += 6) out.push(Array.from(data.subarray(i, i + 6)) as BarTuple)
  return out
}

/** Unions two stretches, or keeps the newer when an unknown part lies between them. Fresh bars win. */
export function joinChunks(old: Chunk | null, fresh: Chunk): Chunk {
  if (!old || old.to < fresh.from || fresh.to < old.from) return !old || fresh.to >= old.to ? fresh : old
  const bars = [
    ...old.bars.filter((b) => b[0] < fresh.from),
    ...fresh.bars,
    ...old.bars.filter((b) => b[0] >= fresh.to),
  ]
  return { from: Math.min(old.from, fresh.from), to: Math.max(old.to, fresh.to), bars }
}

const done = <T>(req: IDBRequest<T>): Promise<T> =>
  new Promise((ok, fail) => {
    req.onsuccess = () => ok(req.result)
    req.onerror = () => fail(req.error)
  })

/** IndexedDB with a small memory layer. Without IndexedDB (some private modes) memory alone does the job. */
export class ChunkStore {
  private readonly memory = new Map<string, Chunk>()
  private readonly small = new Map<string, unknown>()
  private readonly touched = new Set<string>()
  private db: Promise<IDBDatabase | null> | undefined

  private open(): Promise<IDBDatabase | null> {
    this.db ??= new Promise<IDBDatabase | null>((ok) => {
      if (typeof indexedDB === 'undefined') return ok(null)
      let req: IDBOpenDBRequest
      try {
        req = indexedDB.open(DB, 1)
      } catch {
        return ok(null)
      }
      req.onupgradeneeded = () => {
        req.result.createObjectStore('bars', { keyPath: 'id' }).createIndex('used', 'used')
        req.result.createObjectStore('meta')
      }
      req.onerror = req.onblocked = () => ok(null)
      req.onsuccess = () => {
        const db = req.result
        // Another tab wants to upgrade or erase; step aside and reopen on the next use.
        db.onversionchange = () => {
          db.close()
          this.db = undefined
        }
        db.onclose = () => (this.db = undefined)
        ok(db)
        setTimeout(() => void this.prune(db).catch(() => {}), 15000)
      }
    })
    return this.db
  }

  async get(id: string): Promise<Chunk | null> {
    const held = this.memory.get(id)
    if (held) {
      this.remember(id, held)
      return held
    }
    try {
      const db = await this.open()
      if (!db) return null
      const row = (await done(db.transaction('bars').objectStore('bars').get(id))) as Row | undefined
      if (!row) return null
      const chunk = { from: row.from, to: row.to, bars: unpack(row.data) }
      this.remember(id, chunk)
      const today = Math.floor(Date.now() / 86400000)
      if (row.used !== today && !this.touched.has(id)) {
        this.touched.add(id)
        void this.write({ ...row, used: today })
      }
      return chunk
    } catch {
      return null
    }
  }

  put(id: string, chunk: Chunk): void {
    this.remember(id, chunk)
    void this.write({
      id,
      from: chunk.from,
      to: chunk.to,
      data: pack(chunk.bars),
      used: Math.floor(Date.now() / 86400000),
    })
  }

  async getMeta<T>(key: string): Promise<T | undefined> {
    if (this.small.has(key)) return this.small.get(key) as T
    try {
      const db = await this.open()
      if (!db) return undefined
      const value = (await done(db.transaction('meta').objectStore('meta').get(key))) as T | undefined
      if (value !== undefined && !this.small.has(key)) this.small.set(key, value)
      return value
    } catch {
      return undefined
    }
  }

  putMeta(key: string, value: unknown): void {
    this.small.set(key, value)
    void this.open()
      .then((db) => db && done(db.transaction('meta', 'readwrite').objectStore('meta').put(value, key)))
      .catch(() => {})
  }

  private remember(id: string, chunk: Chunk): void {
    this.memory.delete(id)
    this.memory.set(id, chunk)
    if (this.memory.size > MAX_MEMORY) this.memory.delete(this.memory.keys().next().value!)
  }

  /** A full disk or a refused write only costs a later download. */
  private async write(row: Row): Promise<void> {
    try {
      const db = await this.open()
      if (db) await done(db.transaction('bars', 'readwrite').objectStore('bars').put(row))
    } catch {
      // Only a cache.
    }
  }

  /** Forgets the longest unused blocks. Those of Kraken and Hyperliquid stay: they cannot be downloaded again. */
  private async prune(db: IDBDatabase): Promise<void> {
    const store = db.transaction('bars', 'readwrite').objectStore('bars')
    let excess = (await done(store.count())) - MAX_ROWS
    if (excess <= 0) return
    const walk = store.index('used').openKeyCursor()
    walk.onsuccess = () => {
      const cursor = walk.result
      if (!cursor || excess <= 0) return
      if (!/^(kraken|hyperliquid):/.test(String(cursor.primaryKey))) {
        store.delete(cursor.primaryKey)
        excess--
      }
      cursor.continue()
    }
  }
}
