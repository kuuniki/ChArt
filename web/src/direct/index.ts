import { Catalog } from './catalog'
import { ChunkStore } from './chunks'
import { Coinbase } from './coinbase'
import { Engine } from './engine'
import { DirectError } from './errors'
import { Kraken } from './kraken'
import { LocalSocket } from './socket'
import { StateStore } from './state'

/*
 * Wickline without a server: the documented HTTP API and `/ws` protocol, answered in the browser from the
 * public endpoints of Coinbase Exchange and Kraken. Nothing runs until the first call.
 */

interface Parts {
  engine: Engine
  catalog: Catalog
  state: StateStore
}
let made: Parts | undefined
function parts(): Parts {
  if (!made) {
    const store = new ChunkStore()
    const feeds = [new Coinbase(store), new Kraken(store)]
    made = { engine: new Engine(feeds), catalog: new Catalog(feeds, store), state: new StateStore() }
  }
  return made
}

const reply = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

function whole(text: string | null, fallback: number | null, min: number, max: number): number | null {
  if (text === null || text === '') return fallback
  const n = Number(text)
  if (!Number.isFinite(n)) throw new DirectError(400, 'The address holds a number that could not be read.')
  return Math.min(max, Math.max(min, Math.floor(n)))
}

async function route(path: string, init: RequestInit): Promise<Response> {
  const url = new URL(path, 'http://direct')
  const at = url.pathname.replace(/^.*?(?=\/(?:api\/|healthz$))/, '')
  const query = url.searchParams
  const method = (init.method ?? 'GET').toUpperCase()
  const { engine, catalog, state } = parts()

  if (at.startsWith('/api/state/')) {
    // No await before the write: a page that is closing still gets its save in.
    const key = decodeURIComponent(at.slice('/api/state/'.length))
    if (method === 'GET') return reply(state.get(key))
    if (method !== 'PUT') throw new DirectError(405, 'That is not possible here.')
    let body: { rev?: unknown; value?: unknown } | null
    try {
      body = JSON.parse(String(init.body)) as typeof body
    } catch {
      body = null
    }
    if (!body || typeof body.rev !== 'number' || !('value' in body))
      throw new DirectError(400, 'That could not be saved.')
    const result = state.put(key, body.rev, body.value)
    return reply(result, 'value' in result ? 409 : 200)
  }
  if (method !== 'GET') throw new DirectError(501, 'This needs the Wickline server. The web version runs without one.')
  switch (at) {
    case '/healthz':
      return new Response('ok')
    case '/api/me':
      return reply({ login: 'local', name: 'This browser' })
    case '/api/providers':
      return reply(engine.providers())
    case '/api/symbols':
      return reply(await catalog.search(query.get('q') ?? '', whole(query.get('limit'), 50, 1, 200)!))
    case '/api/candles':
      return reply(
        await engine.candles(
          query.get('symbol') ?? '',
          query.get('tf') ?? '',
          whole(query.get('before'), null, 0, 1e11),
          whole(query.get('limit'), 500, 1, 1500)!,
        ),
      )
    default:
      throw new DirectError(501, 'This needs the Wickline server. The web version runs without one.')
  }
}

/** Drop-in for `fetch` on Wickline's own paths. Rejects only when `init.signal` aborts, as `fetch` does. */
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
  constructor(url?: string | URL) {
    const { engine, state } = parts()
    super(engine, state, url)
  }
}

/** Workspace, watchlists, preferences and drawings of this browser as one file. */
export function exportState(): File {
  const saved = parts().state.exportAll()
  return new File([JSON.stringify(saved, null, 2)], `wickline-${saved.savedAt.slice(0, 10)}.json`, {
    type: 'application/json',
  })
}

/** Starts a download of `exportState()`. */
export function downloadState(): void {
  const file = exportState()
  const link = document.createElement('a')
  link.href = URL.createObjectURL(file)
  link.download = file.name
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 60000)
}

/**
 * Reads a file made by `exportState()`. Every open tab hears about it through `{type:"state"}`, so the app
 * reloads those documents by itself. Rejects with a plain sentence; then nothing was changed.
 */
export async function importState(file: Blob): Promise<string[]> {
  return parts().state.importAll(await file.text())
}
