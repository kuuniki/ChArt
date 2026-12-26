/**
 * The preview of Wickit on Cloudflare. It hands out the files of the app to whoever has the private link,
 * and passes a few questions on to TradingView, which browsers may not ask themselves. It stores nothing:
 * prices go from the exchanges straight to the page, and what someone makes stays in their browser.
 */
interface Env {
  ASSETS: { fetch(request: Request): Promise<Response> }
  /** The secret part of the private link. Set as a secret of the Worker, never in the repository. */
  KEY?: string
}

const COOKIE = '__Host-wickit'
const YEAR = 31_536_000
const WWW = 'https://www.tradingview.com'
const PINE = 'https://pine-facade.tradingview.com/pine-facade'
const PATIENCE_MS = 20_000
/** Workers send no name of their own, and TradingView refuses whoever gives none. The server says `wickit` too. */
const ASKING = { redirect: 'manual', headers: { 'User-Agent': 'wickit' } } as const

const EXCHANGES = [
  'https://api.exchange.coinbase.com',
  'wss://ws-feed.exchange.coinbase.com',
  'https://api.kraken.com',
  'wss://ws.kraken.com',
  // As `REST` and `WS` in `web/src/direct/binance.ts`.
  'https://data-api.binance.vision',
  'wss://data-stream.binance.vision',
  'https://api.binance.com',
  'wss://stream.binance.com:9443',
  // As `REST` and `WS` in `web/src/direct/hyperliquid.ts`.
  'https://api.hyperliquid.xyz',
  'wss://api.hyperliquid.xyz',
].join(' ')
/** As in `crates/server/src/api.rs`, and the exchanges on top. */
const SAFETY: Record<string, string> = {
  'Content-Security-Policy': `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ${EXCHANGES}; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`,
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'no-referrer',
  'X-Frame-Options': 'DENY',
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Permissions-Policy': 'camera=(), microphone=(), geolocation=()',
  'Strict-Transport-Security': `max-age=${YEAR}`,
  'X-Robots-Tag': 'noindex, nofollow',
}

function safe(response: Response, more: Record<string, string> = {}): Response {
  const headers = new Headers(response.headers)
  for (const [name, value] of Object.entries({ ...SAFETY, ...more })) headers.set(name, value)
  return new Response(response.body, { status: response.status, headers })
}

const plain = (text: string, status: number): Response =>
  safe(new Response(text, { status, headers: { 'Content-Type': 'text/plain; charset=utf-8' } }), { 'Cache-Control': 'no-store' })

/** Takes as long for a wrong key as for the right one. */
async function same(a: string, b: string): Promise<boolean> {
  const digest = async (text: string) => new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)))
  const [x, y] = await Promise.all([digest(a), digest(b)])
  return x.reduce((differs, byte, i) => differs | (byte ^ y[i]!), 0) === 0
}

function cookieOf(request: Request): string {
  const all = (request.headers.get('Cookie') ?? '').split(/;\s*/)
  return all.find((c) => c.startsWith(`${COOKIE}=`))?.slice(COOKIE.length + 1) ?? ''
}

const LOCKED = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<title>Private</title>
<style>
  body { margin: 0; min-height: 100vh; display: grid; place-content: center; padding: 24px; box-sizing: border-box; background: #1b1820; color: #ece6da; font: 17px/1.5 system-ui, sans-serif; text-align: center }
  h1 { margin: 0 0 8px; font-size: 24px }
  p { margin: 0; max-width: 34ch; color: #a79fb3 }
</style>
<h1>This page is private</h1>
<p>Open it with the full private link you were given.</p>
</html>`

const locked = (): Response =>
  safe(new Response(LOCKED, { status: 401, headers: { 'Content-Type': 'text/html; charset=utf-8' } }), { 'Cache-Control': 'no-store' })

/** The page of a script. TradingView sends us on to its full address; nowhere else is followed. */
async function pageOf(code: string, signal: AbortSignal): Promise<Response> {
  const start = `${WWW}/script/${code}`
  let url = `${start}/`
  for (let hop = 0; hop < 3; hop++) {
    const answer = await fetch(url, { ...ASKING, signal })
    if (answer.status < 300 || answer.status > 399) return answer
    url = new URL(answer.headers.get('Location') ?? '/', url).href
    if (!url.startsWith(start)) return new Response(null, { status: 404 })
  }
  return new Response(null, { status: 502 })
}

const NAME = /^(PUB|STD);[!-~]{1,196}$/
const VERSION = /^[\w.]{1,20}$/

/** Only these questions, each checked, so that nobody can use this to reach anything else. */
function question(path: string, words: URLSearchParams, signal: AbortSignal): Promise<Response> | null {
  const ask = (url: string) => fetch(url, { ...ASKING, signal })
  const page = /^page\/([A-Za-z0-9]{4,16})$/.exec(path)
  if (page) return pageOf(page[1]!, signal)
  switch (path) {
    case 'code': {
      const [part, version] = [words.get('part') ?? '', words.get('version') ?? '']
      if (!NAME.test(part) || !VERSION.test(version)) return null
      return ask(`${PINE}/get/${encodeURIComponent(part)}/${encodeURIComponent(version)}?no_4096=true`)
    }
    case 'libraries': {
      const library = words.get('path') ?? ''
      if (!/^[\w-]{1,60}\/\w{1,100}\/\d{1,6}$/.test(library)) return null
      return ask(`${PINE}/lib_list/?${new URLSearchParams({ lib_id_prefix: library })}`)
    }
    case 'standard':
      return ask(`${PINE}/list?filter=standard`)
    case 'search': {
      const search = (words.get('search') ?? '').slice(0, 100)
      return ask(`${WWW}/pubscripts-suggest-json/?${new URLSearchParams({ search })}`)
    }
    default:
      return null
  }
}

async function tradingView(path: string, words: URLSearchParams): Promise<Response> {
  let answer: Response
  try {
    const asked = question(path, words, AbortSignal.timeout(PATIENCE_MS))
    if (!asked) return plain('Not found', 404)
    answer = await asked
  } catch {
    return plain('TradingView did not answer', 502)
  }
  // 401 means here that the link is missing, and a redirect is an answer that Wickit does not know.
  const status = answer.status === 401 ? 403 : answer.status >= 300 && answer.status < 400 ? 502 : answer.status
  // Never as a page: what TradingView writes must not run on this address.
  return safe(new Response(answer.body, { status, headers: { 'Content-Type': 'text/plain; charset=utf-8' } }), { 'Cache-Control': 'private, no-store' })
}

/** An iPhone gives an app on the Home Screen its own cookies, so the app has to start with the private link. */
async function manifest(response: Response, key: string): Promise<Response> {
  const app = (await response.json()) as Record<string, unknown>
  return safe(Response.json({ ...app, start_url: `/?key=${encodeURIComponent(key)}` }), {
    'Content-Type': 'application/manifest+json',
    'Cache-Control': 'private, no-store',
  })
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url)
    const { pathname: path, searchParams: words } = url
    if (request.method !== 'GET' && request.method !== 'HEAD') return plain('Not allowed', 405)
    // iPhones fetch the icon for the Home Screen without cookies.
    const open = /^\/icon[\w-]*\.(png|svg)$/.test(path)
    const key = env.KEY
    if (!key) return plain('The key of the private link is not set.', 503)
    const given = words.get('key')
    if (path === '/' && given !== null && (await same(given, key))) {
      const cookie = `${COOKIE}=${encodeURIComponent(key)}; Path=/; Max-Age=${YEAR}; Secure; HttpOnly; SameSite=Lax`
      return safe(new Response(null, { status: 303, headers: { Location: '/' } }), { 'Set-Cookie': cookie, 'Cache-Control': 'no-store' })
    }
    if (!open && !(await same(cookieOf(request), encodeURIComponent(key)))) return locked()
    if (path.startsWith('/tradingview/')) return tradingView(path.slice('/tradingview/'.length), words)
    const file = await env.ASSETS.fetch(request)
    if (path === '/manifest.webmanifest' && file.ok) return manifest(file, key)
    // Files with a hash in their name never change. The rest is asked for again each time.
    const hashed = path.startsWith('/assets/') && (file.ok || file.status === 304)
    return safe(file, { 'Cache-Control': hashed ? `private, max-age=${YEAR}, immutable` : 'private, no-cache' })
  },
}
