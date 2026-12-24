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
      ['alpaca', 'us_stocks', false],
      ['oanda', 'forex', false],
    ])
    expect(await ask('/api/symbols?q=aapl&market=us_stocks')).toEqual([])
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
})
