import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ChunkStore } from '../../src/direct/chunks'
import { Coinbase } from '../../src/direct/coinbase'
import { Kraken } from '../../src/direct/kraken'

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
