import { beforeEach, describe, expect, it, vi } from 'vitest'
import { search } from '../../src/direct/catalog'
import { directFetch, DirectSocket } from '../../src/direct/index'

const items = new Map<string, string>()
vi.stubGlobal('localStorage', {
  getItem: (k: string) => items.get(k) ?? null,
  setItem: (k: string, v: string) => void items.set(k, v),
  key: (i: number) => [...items.keys()][i] ?? null,
  get length() {
    return items.size
  },
})

const get = async (key: string) => (await directFetch(`/api/state/${key}`)).json()
const put = (key: string, rev: number, value: unknown) =>
  directFetch(`/api/state/${key}`, { method: 'PUT', body: JSON.stringify({ rev, value }) })
const restore = async (body: Blob) => {
  const answer = await directFetch('/api/backups/restore', { method: 'POST', body })
  return [answer.status, await answer.json()]
}

describe('saved state', () => {
  beforeEach(() => items.clear())

  it('follows the rev protocol', async () => {
    expect(await get('workspace')).toEqual({ rev: 0, value: null })
    expect(await (await put('workspace', 0, { a: 1 })).json()).toEqual({ rev: 1 })
    const stale = await put('workspace', 0, { a: 2 })
    expect([stale.status, await stale.json()]).toEqual([409, { rev: 1, value: { a: 1 } }])
    expect((await put('workspace', 1, 'x'.repeat(300 * 1024))).status).toBe(413)
    expect((await directFetch('/api/state/workspace', { method: 'PUT', body: '{' })).status).toBe(400)
  })

  it('writes before the first await, so a closing page can save', () => {
    void put('prefs', 0, { v: 1 })
    expect(items.size).toBe(1)
  })

  it('puts a copy back with a higher rev and tells the sockets', async () => {
    await put('watchlist', 0, { lists: [1] })
    await put('draw:coinbase:BTC-USD', 0, [1, 2])
    const file = new Blob([await (await directFetch('/api/backups/now')).text()])
    await put('watchlist', 1, { lists: [2] })
    await put('prefs', 0, { zone: 'utc' })
    const seen: unknown[] = []
    const ws = new DirectSocket()
    ws.onmessage = (e) => seen.push(JSON.parse(String(e.data)))
    await new Promise((ok) => (ws.onopen = ok))
    expect(await restore(file)).toEqual([200, { problems: [] }])
    expect(await get('watchlist')).toEqual({ rev: 3, value: { lists: [1] } })
    // What the copy does not have starts over.
    expect(await get('prefs')).toEqual({ rev: 2, value: {} })
    expect((await get('draw:coinbase:BTC-USD')).value).toEqual([1, 2])
    expect(seen).toContainEqual({ type: 'state', key: 'watchlist', rev: 3 })
    ws.close()
  })

  it('refuses other files without changing anything', async () => {
    await put('prefs', 0, 1)
    for (const text of ['nope', '{}', 'null', '{"wickit":2,"state":{"prefs":2}}', '{"wickit":1,"state":{"prefs":2},"scripts":[{"id":"x"}]}'])
      expect((await restore(new Blob([text])))[0]).toBe(400)
    expect(await get('prefs')).toEqual({ rev: 1, value: 1 })
  })

  it('says no more about itself than the server would', async () => {
    const ask = async (path: string) => (await directFetch(path)).json()
    expect(await ask('/api/me')).toMatchObject({ id: 1, session: false })
    const sources = (await ask('/api/providers')) as { id: string; hours: string; keys: boolean | null }[]
    expect(sources.map((s) => [s.id, s.hours, s.keys])).toEqual([
      ['coinbase', 'always', null],
      ['kraken', 'always', null],
      ['binance', 'always', null],
      ['hyperliquid', 'always', null],
      ['alpaca', 'us_stocks', false],
      ['oanda', 'forex', false],
    ])
    // A tab the preview has never heard of holds nothing, and costs no exchange a request.
    expect(await ask('/api/symbols?q=aapl&market=moon')).toEqual([])
    expect(await ask('/api/alerts')).toEqual({ alerts: [], log: [] })
  })

  it('answers unknown paths and aborted calls like a server would', async () => {
    const res = await directFetch('/api/people', { method: 'POST' })
    expect([res.status, typeof (await res.json()).error]).toEqual([501, 'string'])
    await expect(directFetch('/api/me', { signal: AbortSignal.abort() })).rejects.toThrow()
  })
})

describe('search', () => {
  const s = (id: string, base: string, quote: string, name: string) => ({
    id,
    provider: id.split(':')[0]!,
    base,
    quote,
    name,
    tick: 0.01,
    kind: 'crypto',
  })
  const all = [
    s('coinbase:WBTC-USD', 'WBTC', 'USD', 'WBTC'),
    s('coinbase:BTC-EUR', 'BTC', 'EUR', 'Bitcoin'),
    s('coinbase:BTC-USD', 'BTC', 'USD', 'Bitcoin'),
    s('kraken:BTC/USD', 'BTC', 'USD', 'Bitcoin'),
    s('coinbase:BCH-USD', 'BCH', 'USD', 'Bitcoin Cash'),
  ]
  const ids = (q: string) => search(all, q, 10).map((x) => x.id)

  it('puts the exact base first, then major quotes', () => {
    expect(ids('btc')).toEqual([
      'coinbase:BTC-USD',
      'kraken:BTC/USD',
      'coinbase:BTC-EUR',
      'coinbase:WBTC-USD',
    ])
    expect(ids('bitcoin')[3]).toBe('coinbase:BCH-USD')
    expect(ids('BTC/USD')[0]).toBe('coinbase:BTC-USD')
    expect(ids('btc kraken')).toEqual(['kraken:BTC/USD'])
    expect(ids('***')).toEqual([])
  })

  it('keeps its order where no exchange says how much trades', () => {
    const plain = [s('a:BBB-EUR', 'BBB', 'EUR', 'B'), s('a:AAA-USDT', 'AAA', 'USDT', 'A'), s('b:AAA-USD', 'AAA', 'USD', 'A')]
    expect(search(plain, '', 10).map((x) => x.id)).toEqual(['b:AAA-USD', 'a:AAA-USDT', 'a:BBB-EUR'])
  })

  const traded = (id: string, volume?: number) => {
    const [base = '', quote = ''] = id.split(':')[1]!.split(/[-/]/)
    return { ...s(id, base, quote, base), ...(volume === undefined ? {} : { volume }) }
  }
  const markets = [
    traded('coinbase:ETH-USDT', 1300),
    traded('coinbase:ETH-BTC', 900),
    traded('coinbase:ETH-EUR', 500),
    traded('coinbase:ETH-USD', 180000),
    traded('kraken:ETH/USDT', 5500),
    traded('kraken:ETH/USD', 64000),
    traded('kraken:ETH/EUR', 10000),
    traded('kraken:ETH/GBP'),
    traded('coinbase:SOL-USD', 2000),
    traded('kraken:SOL/USD', 100),
    traded('kraken:SOL/USDC', 100.01),
  ]
  const found = (q: string, limit = 20) => search(markets, q, limit).map((x) => [x.id, x.busier])

  it('lists the markets of a coin by how much they trade, and says which have few trades', () => {
    expect(found('eth')).toEqual([
      ['coinbase:ETH-USD', undefined],
      ['kraken:ETH/USD', undefined],
      ['kraken:ETH/EUR', undefined],
      ['kraken:ETH/USDT', 'coinbase:ETH-USD'],
      ['coinbase:ETH-USDT', 'coinbase:ETH-USD'],
      // A price in bitcoin is another thing than a price in dollars, however little it trades.
      ['coinbase:ETH-BTC', undefined],
      // Unknown is not the same as little: it stays where its quote puts it.
      ['kraken:ETH/GBP', undefined],
      // Twenty times less than the same pair elsewhere.
      ['coinbase:ETH-EUR', 'kraken:ETH/EUR'],
    ])
  })

  it('keeps a market paid for in money that few know behind the others, however much it trades', () => {
    const odd = [traded('binance:BTC-U', 53000), traded('binance:BTC-USDT', 30000), traded('coinbase:BTC-USD', 9000), traded('binance:BTC-TRY', 300)]
    expect(search(odd, 'btc', 10).map((x) => x.id)).toEqual(['binance:BTC-USDT', 'coinbase:BTC-USD', 'binance:BTC-U', 'binance:BTC-TRY'])
  })

  it('leaves a market with no volume where it was, such as a share with the letters of a coin', () => {
    const mixed = [traded('alpaca:T-USD'), traded('coinbase:T-USD', 5), traded('coinbase:T-EUR', 50)]
    expect(search(mixed, 't', 10).map((x) => x.id)).toEqual(['alpaca:T-USD', 'coinbase:T-EUR', 'coinbase:T-USD'])
  })

  it('does not take a share for a quiet market of the coin with its letters', () => {
    const mixed = [{ ...traded('hyperliquid:STX-USD', 1), kind: 'stock' }, traded('binance:STX-USDT', 1000000)]
    expect(search(mixed, 'stx', 10).map((x) => [x.id, x.busier])).toEqual([
      ['binance:STX-USDT', undefined],
      ['hyperliquid:STX-USD', undefined],
    ])
  })

  it('draws the line at twenty times', () => {
    expect(found('sol')).toEqual([
      ['coinbase:SOL-USD', undefined],
      ['kraken:SOL/USDC', undefined],
      ['kraken:SOL/USD', 'coinbase:SOL-USD'],
    ])
  })

  it('offers the busy market to whoever types a quiet one by name', () => {
    expect(found('ethusdt')).toEqual([
      ['kraken:ETH/USDT', 'coinbase:ETH-USD'],
      ['coinbase:ETH-USDT', 'coinbase:ETH-USD'],
      ['coinbase:ETH-USD', undefined],
    ])
    expect(found('ethusdt', 2).map((x) => x[0])).toEqual(['kraken:ETH/USDT', 'coinbase:ETH-USDT'])
    // Already in the list: not a second time.
    expect(found('eth').filter((x) => x[0] === 'coinbase:ETH-USD').length).toBe(1)
    expect(found('eth usd kraken')).toEqual([['kraken:ETH/USD', undefined]])
  })

  it('leaves the lists themselves alone', () => {
    found('eth')
    expect(markets.some((m) => 'busier' in m)).toBe(false)
  })

  const contract = (base: string, name: string, kind = 'stock') => ({ ...s(`hyperliquid:${base}`, base, 'USD', name), kind })
  const contracts = [
    contract('TQQQ', 'Stock contract · nasdaq100, etf'),
    contract('STX', 'Stock contract · seagate, hdd'),
    contract('XYZ100', 'Index contract · nasdaq, qqq', 'index'),
    contract('U', 'Stock contract · unity, gaming'),
    contract('TSLA', 'Stock contract · tesla, ev'),
  ]
  const bases = (q: string) => search(contracts, q, 10).map((x) => x.base)

  it('finds a contract by the words that say what it follows, a whole word before the start of one', () => {
    expect(bases('tesla')).toEqual(['TSLA'])
    expect(bases('nasdaq')).toEqual(['XYZ100', 'TQQQ'])
    expect(bases('nas')).toEqual(['TQQQ', 'XYZ100'])
    expect(bases('index contract')).toEqual(['XYZ100'])
  })

  it('shows a list as its exchange gave it while nothing is typed', () => {
    // Not the shortest name first, and not the share that has the letters of a coin.
    expect(bases('')).toEqual(['TQQQ', 'STX', 'XYZ100', 'U', 'TSLA'])
    const coins = [s('a:STX-USD', 'STX', 'USD', 'Stacks'), s('a:ZZZ-USD', 'ZZZ', 'USD', 'ZZZ'), s('a:SOL-USD', 'SOL', 'USD', 'Solana')]
    expect(search([...contracts, ...coins], '', 3).map((x) => x.id)).toEqual(['a:SOL-USD', 'a:STX-USD', 'hyperliquid:TQQQ'])
  })
})
