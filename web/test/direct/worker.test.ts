import { afterEach, describe, expect, it, vi } from 'vitest'
import worker from '../../../cloudflare/worker'
import { REST, WS } from '../../src/direct/binance'
import * as hyperliquid from '../../src/direct/hyperliquid'

const KEY = 'a-long-secret'
const ASSETS = {
  fetch: async (request: Request) => {
    const path = new URL(request.url).pathname
    if (path === '/manifest.webmanifest') return Response.json({ name: 'Wickit', start_url: '/' })
    return path === '/' || path === '/icon-180.png' || path === '/assets/index-1.js' ? new Response('file') : new Response('', { status: 404 })
  },
}
const get = (path: string, cookie = '', env: { KEY?: string } = { KEY }) =>
  worker.fetch(new Request(`https://preview.test${path}`, cookie ? { headers: { Cookie: `other=1; __Host-wickit=${cookie}` } } : {}), { ASSETS, ...env })

afterEach(() => vi.unstubAllGlobals())

describe('the preview on Cloudflare', () => {
  it('lets nobody in without the private link', async () => {
    for (const path of ['/', '/assets/index-1.js', '/manifest.webmanifest', '/tradingview/standard', '/?key=wrong', '/?key=']) {
      const answer = await get(path)
      expect([path, answer.status]).toEqual([path, 401])
      expect(await answer.text()).not.toContain('file')
    }
    expect((await get('/', 'wrong')).status).toBe(401)
    expect((await get('/', '', {})).status).toBe(503)
    expect((await get('/icon-180.png')).status).toBe(200)
  })

  it('takes the key out of the address and remembers it', async () => {
    const answer = await get(`/?key=${KEY}`)
    expect([answer.status, answer.headers.get('Location')]).toEqual([303, '/'])
    expect(answer.headers.get('Set-Cookie')).toMatch(/^__Host-wickit=a-long-secret; Path=\/; .*Secure; HttpOnly; SameSite=Lax$/)
    const page = await get('/', KEY)
    expect([page.status, await page.text()]).toEqual([200, 'file'])
    expect(page.headers.get('Content-Security-Policy')).toContain("frame-ancestors 'none'")
    expect(page.headers.get('Cache-Control')).toBe('private, no-cache')
    expect((await get('/assets/index-1.js', KEY)).headers.get('Cache-Control')).toContain('immutable')
    const missing = await get('/assets/index-0.js', KEY)
    expect([missing.status, missing.headers.get('Cache-Control')]).toEqual([404, 'private, no-cache'])
  })

  it('lets the page reach every address that the Binance and Hyperliquid feeds ask', async () => {
    const policy = (await get('/', KEY)).headers.get('Content-Security-Policy')!
    for (const address of [...REST, ...WS, hyperliquid.REST, hyperliquid.WS]) expect(policy).toMatch(new RegExp(` ${new URL(address).origin}[ ;]`))
  })

  it('starts the app on the Home Screen with the private link', async () => {
    expect(await (await get('/manifest.webmanifest', KEY)).json()).toEqual({ name: 'Wickit', start_url: `/?key=${KEY}` })
  })

  it('asks TradingView only what Wickit needs', async () => {
    const asked: string[] = []
    let answers = [new Response('{}')]
    vi.stubGlobal('fetch', async (url: string, how: RequestInit) => {
      asked.push(url)
      // TradingView refuses a question without a name, and a Worker sends none by itself.
      expect(new Headers(how.headers).get('User-Agent')).toBe('wickit')
      return answers.shift()!
    })
    const ask = (path: string) => get(`/tradingview/${path}`, KEY)
    for (const path of ['', 'code?part=USER;1&version=last', 'code?part=PUB;1&version=../x', 'libraries?path=../../x', 'page/..%2f..%2fetc', 'https://example.com/'])
      expect([path, (await ask(path)).status]).toEqual([path, 404])
    expect(asked).toEqual([])

    const code = await ask('code?part=STD%3B24h%25Volume%2F..&version=last')
    expect(asked).toEqual(['https://pine-facade.tradingview.com/pine-facade/get/STD%3B24h%25Volume%2F../last?no_4096=true'])
    expect(code.headers.get('Content-Type')).toBe('text/plain; charset=utf-8')

    const to = (Location: string) => new Response(null, { status: 301, headers: { Location } })
    answers = [to('/script/AbC123xy-Name/'), new Response('<html>')]
    expect(await (await ask('page/AbC123xy')).text()).toBe('<html>')
    answers = [to('https://example.com/script/AbC123xy/')]
    expect((await ask('page/AbC123xy')).status).toBe(404)
    answers = [new Response('', { status: 401 })]
    expect((await ask('standard')).status).toBe(403)
  })
})
