import type { Me } from '../account/types'
import type { Wanted } from '../indicators/types'
import { librariesOf, readScript } from '../indicators/engine'
import type { ProviderInfo } from '../lib/types'
import { Binance } from './binance'
import { Catalog } from './catalog'
import { ChunkStore } from './chunks'
import { Coinbase } from './coinbase'
import { makeCopy, putBack, readCopy } from './copy'
import { Engine } from './engine'
import { DirectError } from './errors'
import { Kraken } from './kraken'
import { Shelf } from './scripts'
import { LocalSocket } from './socket'
import { StateStore } from './state'
import { TradingView } from './tradingview'

/*
 * Wickit without its server, for the preview on Cloudflare: the HTTP API and the `/ws` protocol, answered in
 * the page from the public endpoints of Coinbase Exchange, Kraken and Binance. What someone makes stays in this
 * browser. Nothing runs until the first call.
 */

interface Parts {
  engine: Engine
  catalog: Catalog
  state: StateStore
  shelf: Shelf
}
let made: Parts | undefined
function parts(): Parts {
  if (!made) {
    const store = new ChunkStore()
    const feeds = [new Coinbase(store), new Kraken(store), new Binance(store)]
    const reader = { read: async (code: Parameters<typeof readScript>[0]) => (await readScript(code)).learned, needs: librariesOf }
    made = {
      engine: new Engine(feeds),
      catalog: new Catalog(feeds, store),
      state: new StateStore(),
      shelf: new Shelf(new TradingView(), reader),
    }
  }
  return made
}

const NEEDS_SERVER = 'This needs Wickit on your NAS. The preview runs without a server.'
const ME: Me = { id: 1, name: 'This browser', owner: true, session: false }
/** What the server has besides: the search and the settings say so. */
const ELSEWHERE: ProviderInfo[] = [
  { id: 'alpaca', name: 'Alpaca', notes: 'US stocks and ETFs, with your own free keys.', status: 'idle', hours: 'us_stocks', volume: 'delayed', keys: false },
  { id: 'oanda', name: 'OANDA', notes: 'Forex, gold and oil, with your own free key.', status: 'idle', hours: 'forex', volume: 'ticks', keys: false },
]

const reply = (body: unknown, status = 200): Response =>
  status === 204 ? new Response(null, { status }) : new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

function whole(text: string | null, fallback: number | null, min: number, max: number): number | null {
  if (text === null || text === '') return fallback
  const n = Number(text)
  if (!Number.isFinite(n)) throw new DirectError(400, 'The address holds a number that could not be read.')
  return Math.min(max, Math.max(min, Math.floor(n)))
}

function bodyOf(init: RequestInit): Record<string, unknown> {
  let body: unknown
  try {
    body = JSON.parse(String(init.body))
  } catch {
    body = null
  }
  if (typeof body !== 'object' || body === null) throw new DirectError(400, 'That could not be read.')
  return body as Record<string, unknown>
}

function stateCall(state: StateStore, key: string, method: string, init: RequestInit): Response {
  // No await before the write: a page that is closing still gets its save in.
  if (method === 'GET') return reply(state.get(key))
  if (method !== 'PUT') throw new DirectError(405, 'That is not possible here.')
  const body = bodyOf(init)
  if (typeof body['rev'] !== 'number' || !('value' in body)) throw new DirectError(400, 'That could not be saved.')
  const result = state.put(key, body['rev'], body['value'])
  return reply(result, 'value' in result ? 409 : 200)
}

async function scriptCall(shelf: Shelf, at: string, method: string, query: URLSearchParams, init: RequestInit): Promise<Response> {
  switch (`${method} ${at}`) {
    case 'GET ':
      return reply({ fetching: shelf.fetching, scripts: await shelf.list() })
    case 'POST ':
      return reply({ script: await shelf.add(bodyOf(init) as unknown as Wanted) })
    case 'GET find':
      return reply(await shelf.find(query.get('q') ?? ''))
    case 'PUT fetching':
      shelf.fetching = bodyOf(init)['on'] === true
      return reply(null, 204)
  }
  const [id = '', what = ''] = at.split('/').map(decodeURIComponent)
  switch (`${method} ${what}`) {
    case 'GET ':
      return reply(await shelf.get(id))
    case 'DELETE ':
      await shelf.remove(id)
      return reply(null, 204)
    case 'POST restore':
      await shelf.restore(id)
      return reply(null, 204)
    case 'POST renew':
      return reply({ script: await shelf.renew(id) })
    default:
      throw new DirectError(404, 'There is no such API call.')
  }
}

async function route(path: string, init: RequestInit): Promise<Response> {
  const { pathname: at, searchParams: query } = new URL(path, 'http://direct')
  const method = (init.method ?? 'GET').toUpperCase()
  const { engine, catalog, state, shelf } = parts()
  if (at.startsWith('/api/state/')) return stateCall(state, decodeURIComponent(at.slice('/api/state/'.length)), method, init)
  if (/^\/api\/scripts(\/|$)/.test(at)) return scriptCall(shelf, at.slice('/api/scripts/'.length), method, query, init)
  if (method === 'POST' && at === '/api/backups/restore')
    return reply({ problems: await putBack(readCopy(await (init.body as Blob).text()), state, shelf) })
  if (method !== 'GET') throw new DirectError(501, NEEDS_SERVER)
  switch (at) {
    case '/api/me':
      return reply(ME)
    case '/api/providers':
      return reply([...engine.providers(), ...ELSEWHERE])
    case '/api/hours':
      return reply({ us_stocks: [], us_extended: [], forex: [] })
    case '/api/symbols': {
      const market = query.get('market')
      if (market && market !== 'always') return reply([])
      return reply(await catalog.search(query.get('q') ?? '', whole(query.get('limit'), 50, 1, 200)!))
    }
    case '/api/candles':
      return reply(
        await engine.candles(
          query.get('symbol') ?? '',
          query.get('tf') ?? '',
          whole(query.get('before'), null, 0, 1e11),
          whole(query.get('limit'), 500, 1, 1500)!,
        ),
      )
    case '/api/backups/now':
      return reply(await makeCopy(state, shelf))
    case '/api/alerts':
      return reply({ alerts: [], log: [] })
    case '/api/push':
      return reply({ publicKey: '', devices: [] })
    case '/api/keys':
      return reply([])
    default:
      throw new DirectError(501, NEEDS_SERVER)
  }
}

/** Drop-in for `fetch` on Wickit's own paths. Rejects only when `init.signal` aborts, as `fetch` does. */
export function directFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const signal = init.signal
  if (signal?.aborted) return Promise.reject(signal.reason)
  const answer = route(path, init).catch((error: unknown) => {
    if (error instanceof DirectError) return reply({ error: error.message }, error.status)
    console.error(error)
    return reply({ error: 'Something went wrong in this page. Reload it.' }, 500)
  })
  if (!signal) return answer
  return new Promise((ok, fail) => {
    const stop = () => fail(signal.reason)
    signal.addEventListener('abort', stop, { once: true })
    void answer.then(ok).finally(() => signal.removeEventListener('abort', stop))
  })
}

/** Drop-in for `new WebSocket('…/ws')`. */
export class DirectSocket extends LocalSocket {
  constructor() {
    const { engine, state, shelf } = parts()
    super(engine, state, shelf)
  }
}
