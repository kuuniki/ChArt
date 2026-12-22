import { beforeEach, describe, expect, it, vi } from 'vitest'
import { search } from '../../src/direct/catalog'
import { directFetch, DirectSocket, exportState, importState } from '../../src/direct/index'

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

  it('exports, imports with a higher rev and tells the sockets', async () => {
    await put('watchlist', 0, { lists: [1] })
    await put('drawings/coinbase:BTC-USD', 0, [1, 2])
    const file = exportState()
    await put('watchlist', 1, { lists: [2] })
    const seen: unknown[] = []
    const ws = new DirectSocket()
    ws.onmessage = (e) => seen.push(JSON.parse(String(e.data)))
    await new Promise((ok) => (ws.onopen = ok))
    expect(await importState(file)).toEqual(['drawings/coinbase:BTC-USD', 'watchlist'])
    expect(await get('watchlist')).toEqual({ rev: 3, value: { lists: [1] } })
    expect(seen).toContainEqual({ type: 'state', key: 'watchlist', rev: 3 })
    ws.close()
  })

  it('refuses other files without changing anything', async () => {
    await put('prefs', 0, 1)
    for (const text of ['nope', '{}', 'null', '{"format":"wickline-state","version":1,"state":{"prefs":2,"../x y":1}}'])
      await expect(importState(new Blob([text]))).rejects.toThrow()
    expect(await get('prefs')).toEqual({ rev: 1, value: 1 })
  })

  it('answers unknown paths and aborted calls like a server would', async () => {
    const res = await directFetch('/api/alerts')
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
