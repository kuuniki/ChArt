import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Catalog } from '../../src/direct/catalog'
import { ChunkStore } from '../../src/direct/chunks'
import { Coinbase } from '../../src/direct/coinbase'
import type { Feed } from '../../src/direct/feed'
import { Kraken } from '../../src/direct/kraken'
import type { SymbolInfo } from '../../src/lib/types'

/** Answers each address with what `routes` holds for its path; a number is an HTTP error. */
function exchange(routes: Record<string, unknown>) {
  const asked: string[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const path = new URL(input).pathname
      asked.push(path)
      const answer = routes[path]
      if (answer === 'never') return new Promise(() => {})
      return typeof answer === 'number' ? new Response('{}', { status: answer }) : Response.json(answer)
    }),
  )
  return asked
}

const product = (id: string) => {
  const [base, quote] = id.split('-')
  return { id, base_currency: base, quote_currency: quote, status: 'online', quote_increment: '0.01' }
}
const pair = (wsname: string) => ({ wsname, status: 'online', tick_size: '0.01' })

describe('how much a market trades', () => {
  beforeEach(() => void vi.useFakeTimers())
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  async function list(feed: Coinbase | Kraken) {
    const job = feed.symbols()
    await vi.advanceTimersByTimeAsync(30000)
    return (await job).map((s) => [s.id, s.volume])
  }

  it('comes with the symbols of Coinbase', async () => {
    exchange({
      '/products': [product('ETH-USD'), product('ETH-USDT'), product('NEW-USD')],
      '/products/stats': {
        'ETH-USD': { stats_30day: { volume: '5370662.9' }, stats_24hour: { last: '1556.5', volume: '184876.95873021' } },
        // An empty text is not zero.
        'ETH-USDT': { stats_24hour: { volume: '' } },
      },
    })
    expect(await list(new Coinbase(new ChunkStore()))).toEqual([
      ['coinbase:ETH-USD', 184876.95873021],
      ['coinbase:ETH-USDT', undefined],
      ['coinbase:NEW-USD', undefined],
    ])
  })

  it('comes with the symbols of Kraken, under the names of its pair list', async () => {
    exchange({
      '/0/public/AssetPairs': { error: [], result: { XETHZUSD: pair('ETH/USD'), XBTUSDT: pair('XBT/USDT'), NEWUSD: pair('NEW/USD') } },
      '/0/public/Ticker': {
        error: [],
        result: { XETHZUSD: { v: ['63877.3', '64762.62788914'], t: [53182, 54012] }, XBTUSDT: { v: ['285.9', '287.88'] } },
      },
    })
    expect(await list(new Kraken(new ChunkStore()))).toEqual([
      ['kraken:ETH/USD', 64762.62788914],
      ['kraken:BTC/USDT', 287.88],
      ['kraken:NEW/USD', undefined],
    ])
  })

  it('never costs the list of symbols', async () => {
    exchange({ '/products': [product('ETH-USD')], '/products/stats': 500 })
    expect(await list(new Coinbase(new ChunkStore()))).toEqual([['coinbase:ETH-USD', undefined]])
    exchange({ '/products': [product('ETH-USD')], '/products/stats': 'never' })
    expect(await list(new Coinbase(new ChunkStore()))).toEqual([['coinbase:ETH-USD', undefined]])
    exchange({ '/0/public/AssetPairs': { error: [], result: { XETHZUSD: pair('ETH/USD') } }, '/0/public/Ticker': { error: ['EGeneral:Internal error'] } })
    expect(await list(new Kraken(new ChunkStore()))).toEqual([['kraken:ETH/USD', undefined]])
  })

  it('does not hold the list back for long', async () => {
    exchange({ '/products': [product('ETH-USD')], '/products/stats': 'never' })
    const job = new Coinbase(new ChunkStore()).symbols()
    let done = false
    void job.then(() => (done = true))
    await vi.advanceTimersByTimeAsync(3900)
    expect(done).toBe(false)
    await vi.advanceTimersByTimeAsync(200)
    expect(done).toBe(true)
  })
})

describe('the tabs of the search', () => {
  const market = (id: string, kind: string): SymbolInfo => ({ id, provider: id.split(':')[0]!, base: id.split(':')[1]!, quote: 'USD', name: id, tick: 0.01, kind })
  const feed = (id: string, list: SymbolInfo[]) => ({ id, symbols: async () => list }) as unknown as Feed
  const catalog = new Catalog(
    [
      feed('a', [market('a:BTC', 'crypto'), market('a:EUR', 'forex')]),
      feed('b', [market('b:TSLA', 'stock'), market('b:SPY', 'etf'), market('b:SP500', 'index'), market('b:GOLD', 'commodity'), market('b:JPY', 'forex')]),
    ],
    new ChunkStore(),
  )
  const tab = async (market?: string) => (await catalog.search('', 10, market)).map((s) => s.id)

  it('hold a market by what it is, not by the hours its source keeps', async () => {
    expect(await tab('always')).toEqual(['a:BTC'])
    expect(await tab('us_stocks')).toEqual(['b:TSLA', 'b:SPY', 'b:SP500'])
    expect(await tab('forex')).toEqual(['a:EUR', 'b:GOLD', 'b:JPY'])
    expect((await tab()).length).toBe(7)
    expect(await tab('moon')).toEqual([])
  })
})

describe('the saved list of an exchange', () => {
  beforeEach(() => void vi.useFakeTimers())
  afterEach(() => void vi.useRealTimers())

  const market = (id: string, volume?: number): SymbolInfo => ({
    id: `x:${id}`,
    provider: 'x',
    base: id.split('-')[0]!,
    quote: id.split('-')[1]!,
    name: id,
    tick: 0.01,
    kind: 'crypto',
    ...(volume === undefined ? {} : { volume }),
  })
  /** A catalog over one exchange that gives `answers` one after the other, and what it has saved. */
  function catalog(answers: (SymbolInfo[] | Error)[], saved?: unknown) {
    const meta = new Map<string, unknown>(saved ? [['symbols:x', saved]] : [])
    const store = { getMeta: async (key: string) => meta.get(key), putMeta: (key: string, value: unknown) => void meta.set(key, value) }
    const feed = {
      id: 'x',
      symbols: async () => {
        const next = answers.shift()
        if (!next || next instanceof Error) throw next ?? new Error('no answer left')
        return next
      },
    }
    const it = new Catalog([feed as unknown as Feed], store as unknown as ChunkStore)
    return { volumes: async () => (await it.search('eth', 10)).map((s) => [s.id, s.volume]), meta }
  }
  const HOUR = 3600 * 1000

  it('keeps the volumes it knew when a list comes without them, and asks again soon', async () => {
    const full = [market('ETH-USD', 7), market('ETH-EUR', 2)]
    const bare = [market('ETH-USD'), market('ETH-GBP')]
    const { volumes } = catalog([full, bare, full])
    expect(await volumes()).toEqual([['x:ETH-USD', 7], ['x:ETH-EUR', 2]])
    await vi.advanceTimersByTimeAsync(7 * HOUR)
    // What is held answers at once, and the new list is there for the next question.
    await volumes()
    expect(await volumes()).toEqual([['x:ETH-USD', 7], ['x:ETH-GBP', undefined]])
    await vi.advanceTimersByTimeAsync(HOUR / 4)
    await volumes()
    expect(await volumes()).toEqual([['x:ETH-USD', 7], ['x:ETH-EUR', 2]])
  })

  it('waits for a new list when the saved one is from an older version, and falls back on it', async () => {
    const old = { at: Date.now(), list: [market('ETH-USD')] }
    const fresh = catalog([[market('ETH-USD', 7)]], old)
    expect(await fresh.volumes()).toEqual([['x:ETH-USD', 7]])
    expect(fresh.meta.get('symbols:x')).toMatchObject({ form: 2, bare: false })

    const down = catalog([new Error('unreachable')], old)
    expect(await down.volumes()).toEqual([['x:ETH-USD', undefined]])
  })
})
