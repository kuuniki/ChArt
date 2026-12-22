/**
 * Stand-in for the Wickline server: the documented API and WebSocket with made-up prices.
 *   node dev/mock.ts            API on 127.0.0.1:8788, used by `npm run dev`
 *   node dev/mock.ts --static   also serves dist/ with the production content policy
 * GET /__mock/feed?provider=kraken&state=down and /__mock/drop simulate trouble.
 */
import { readFile } from 'node:fs/promises'
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import { extname, join, normalize } from 'node:path'
import { WebSocketServer, type WebSocket } from 'ws'
import { bucketStart, isTimeframe, tfSeconds, type Timeframe } from '../src/lib/timeframe.ts'
import type { BarTuple, SymbolInfo } from '../src/lib/types.ts'

const PORT = Number(process.env['PORT'] ?? 8788)
const STATIC = process.argv.includes('--static')
const DIST = new URL('../dist/', import.meta.url).pathname
const now = () => Date.now() / 1000
const HISTORY_START = Math.floor(now() / 86400) * 86400 - 900 * 86400

const COINS: [string, string, number, number][] = [
  ['BTC', 'Bitcoin', 97000, 0.01],
  ['ETH', 'Ether', 3400, 0.01],
  ['SOL', 'Solana', 190, 0.01],
  ['XRP', 'XRP', 2.3, 0.0001],
  ['ADA', 'Cardano', 0.92, 0.0001],
  ['DOGE', 'Dogecoin', 0.33, 0.00001],
  ['AVAX', 'Avalanche', 38, 0.01],
  ['LINK', 'Chainlink', 22, 0.001],
  ['LTC', 'Litecoin', 105, 0.01],
  ['DOT', 'Polkadot', 7.1, 0.001],
  ['SHIB', 'Shiba Inu', 0.0000221, 0.00000001],
  ['PEPE', 'Pepe', 0.0000178, 0.00000001],
]
const SYMBOLS: (SymbolInfo & { start: number })[] = COINS.flatMap(([base, name, start, tick]) => [
  { id: `coinbase:${base}-USD`, provider: 'coinbase', base, quote: 'USD', name: `${name} / US Dollar`, tick, kind: 'crypto', start },
  { id: `kraken:${base}/USD`, provider: 'kraken', base, quote: 'USD', name: `${name} / US Dollar`, tick, kind: 'crypto', start },
  { id: `kraken:${base}/EUR`, provider: 'kraken', base, quote: 'EUR', name: `${name} / Euro`, tick, kind: 'crypto', start: start * 0.95 },
])
const providers = [
  { id: 'coinbase', name: 'Coinbase', notes: 'Live trades with full history.', status: 'live' },
  { id: 'kraken', name: 'Kraken', notes: 'Live bars. Older history is limited to the newest 720 bars per timeframe, plus whatever this server has stored.', status: 'live' },
]

function noise(seed: number, n: number): number {
  let x = Math.imul(n ^ (seed * 374761393), 668265263)
  x = Math.imul(x ^ (x >>> 13), 1274126177)
  return ((x ^ (x >>> 16)) >>> 0) / 2147483648 - 1
}
const OCTAVES = Array.from({ length: 18 }, (_, i) => 20 * 2.3 ** i)

/** Price is a pure function of time, so every timeframe agrees with every other. */
function price(s: { id: string; start: number; tick: number }, t: number): number {
  let seed = 7
  for (const ch of s.id.slice(s.id.indexOf(':') + 1, s.id.indexOf(':') + 4)) seed = seed * 31 + ch.charCodeAt(0)
  let sum = 0
  OCTAVES.forEach((period, i) => {
    const x = t / period
    const n = Math.floor(x)
    const f = x - n
    const u = f * f * (3 - 2 * f)
    sum += (noise(seed + i, n) * (1 - u) + noise(seed + i, n + 1) * u) * Math.sqrt(period)
  })
  return Math.round((s.start * Math.exp(sum * 0.0000195)) / s.tick) * s.tick
}

function bar(s: SymbolInfo & { start: number }, tf: Timeframe, t: number): BarTuple {
  const end = Math.min(t + tfSeconds(tf), now())
  const o = price(s, t)
  const c = price(s, end)
  let h = Math.max(o, c)
  let l = Math.min(o, c)
  for (let i = 1; i < 12; i++) {
    const p = price(s, t + ((end - t) * i) / 12)
    h = Math.max(h, p)
    l = Math.min(l, p)
  }
  const busy = 0.35 + (h - l) / o / 0.0004 / Math.sqrt(tfSeconds(tf) / 60)
  const v = ((busy * (end - t)) / s.start) * 9000 * (1.2 + noise(5, Math.floor(t / 60)))
  const dp = Math.round(-Math.log10(s.tick))
  return [t, ...[o, h, l, c].map((x) => Number(x.toFixed(dp))), Number(v.toPrecision(6))] as BarTuple
}

function candles(s: SymbolInfo & { start: number }, tf: Timeframe, before: number, limit: number) {
  const size = tfSeconds(tf)
  const floor = s.provider === 'kraken' ? Math.max(HISTORY_START, bucketStart(now(), tf) - 719 * size) : HISTORY_START
  const bars: BarTuple[] = []
  let t = bucketStart(Math.min(before - 0.001, now()), tf)
  for (; bars.length < limit && t >= floor; t -= size) bars.push(bar(s, tf, t))
  return { bars: bars.reverse(), more: t >= floor }
}

const state = new Map<string, { rev: number; value: unknown }>()
const clients = new Map<WebSocket, { subs: Map<string, { s: (typeof SYMBOLS)[number]; tf: Timeframe }>; quotes: string[] }>()
const broadcast = (msg: object) => {
  for (const ws of clients.keys()) ws.send(JSON.stringify(msg))
}

const TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
  '.webmanifest': 'application/manifest+json',
}
const CSP =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'"

async function handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
  const url = new URL(req.url ?? '/', 'http://mock')
  const q = url.searchParams
  const json = (status: number, body: unknown) => {
    res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
    res.end(JSON.stringify(body))
  }
  if (url.pathname === '/healthz') return void res.end('ok')
  if (url.pathname === '/__mock/feed') {
    const p = providers.find((x) => x.id === q.get('provider'))
    if (p) broadcast({ type: 'status', provider: p.id, state: (p.status = q.get('state') ?? 'live') })
    return json(200, providers)
  }
  if (url.pathname === '/__mock/drop') {
    for (const ws of clients.keys()) ws.terminate()
    return json(200, {})
  }
  if (url.pathname === '/__mock/state') return json(200, Object.fromEntries(state))
  if (url.pathname === '/api/me') return json(200, { login: 'you@example.com', name: 'Sample user' })
  if (url.pathname === '/api/providers') return json(200, providers)
  if (url.pathname === '/api/symbols') {
    const text = (q.get('q') ?? '').toUpperCase()
    const rank = (s: SymbolInfo) => (s.base === text ? 0 : s.base.startsWith(text) ? 1 : 2)
    const found = SYMBOLS.filter((s) => `${s.id} ${s.name}`.toUpperCase().includes(text)).sort((a, b) => rank(a) - rank(b))
    return json(200, found.slice(0, Number(q.get('limit') ?? 50)).map(({ start: _, ...s }) => s))
  }
  if (url.pathname === '/api/candles') {
    const s = SYMBOLS.find((x) => x.id === q.get('symbol'))
    const tf = q.get('tf')
    if (!s || !isTimeframe(tf)) return json(404, { error: 'This source does not list that symbol.' })
    const limit = Math.min(1500, Number(q.get('limit') ?? 500))
    return json(200, { symbol: s.id, tf, ...candles(s, tf, Number(q.get('before') ?? Infinity), limit) })
  }
  const key = /^\/api\/state\/(workspace|watchlist|prefs)$/.exec(url.pathname)?.[1]
  if (key) {
    const held = state.get(key) ?? { rev: 0, value: null }
    if (req.method !== 'PUT') return json(200, held)
    let text = ''
    for await (const chunk of req) text += String(chunk)
    const sent = JSON.parse(text) as { rev: number; value: unknown }
    if (sent.rev !== held.rev) return json(409, held)
    state.set(key, { rev: held.rev + 1, value: sent.value })
    json(200, { rev: held.rev + 1 })
    return broadcast({ type: 'state', key, rev: held.rev + 1 })
  }
  if (STATIC) {
    const path = normalize(url.pathname === '/' ? '/index.html' : url.pathname)
    const body = await readFile(join(DIST, path)).catch(() => null)
    if (body) {
      res.writeHead(200, { 'Content-Type': TYPES[extname(path)] ?? 'application/octet-stream', 'Content-Security-Policy': CSP })
      return void res.end(body)
    }
  }
  json(404, { error: 'Not found.' })
}

const server = createServer((req, res) => {
  handle(req, res).catch((error: unknown) => {
    console.error(error)
    res.writeHead(500).end()
  })
})
const wss = new WebSocketServer({ server, path: '/ws' })
wss.on('connection', (ws) => {
  const mine = { subs: new Map<string, { s: (typeof SYMBOLS)[number]; tf: Timeframe }>(), quotes: [] as string[] }
  clients.set(ws, mine)
  ws.on('close', () => clients.delete(ws))
  ws.on('message', (raw) => {
    const m = JSON.parse(String(raw)) as { op: string; symbol?: string; tf?: string; symbols?: string[] }
    const s = SYMBOLS.find((x) => x.id === m.symbol)
    if (m.op === 'sub' && s && isTimeframe(m.tf)) mine.subs.set(`${s.id}|${m.tf}`, { s, tf: m.tf })
    else if (m.op === 'unsub') mine.subs.delete(`${m.symbol}|${m.tf}`)
    else if (m.op === 'quotes') mine.quotes = m.symbols ?? []
    else if (m.op === 'ping') ws.send('{"type":"pong"}')
  })
})

let last = now()
setInterval(() => {
  const t = now()
  const up = (id: string) => providers.find((p) => id.startsWith(`${p.id}:`))?.status === 'live'
  for (const [ws, mine] of clients) {
    for (const { s, tf } of mine.subs.values()) {
      if (!up(s.id)) continue
      const start = bucketStart(t, tf)
      const send = (at: number, closed: boolean) =>
        ws.send(JSON.stringify({ type: 'bar', symbol: s.id, tf, bar: bar(s, tf, at), closed }))
      if (bucketStart(last, tf) !== start) send(bucketStart(last, tf), true)
      send(start, false)
    }
    for (const id of mine.quotes) {
      const s = SYMBOLS.find((x) => x.id === id)
      if (s && up(id)) ws.send(JSON.stringify({ type: 'quote', symbol: id, last: price(s, t), open24h: price(s, t - 86400) }))
    }
  }
  last = t
}, 200)

server.listen(PORT, '127.0.0.1', () => console.log(`Mock Wickline server on http://127.0.0.1:${PORT}`))
