import { beforeEach, describe, expect, it, vi } from 'vitest'
import { readFile } from 'node:fs/promises'
import { Shelf, type Reader } from '../../src/direct/scripts'
import { codeIn, ideaIn, plausible, TradingView } from '../../src/direct/tradingview'
import { IndicatorEngine } from '../../src/indicators/wasm'

const saved = new Map<string, string>()
vi.stubGlobal('localStorage', { getItem: (k: string) => saved.get(k) ?? null, setItem: (k: string, v: string) => void saved.set(k, v) })

const module = await WebAssembly.compile(await readFile(new URL('../../src/indicators/scripts.wasm', import.meta.url)))
const engine = async () => new IndicatorEngine(await WebAssembly.instantiate(module, {}))
const reader: Reader = {
  read: async (code) => (await engine()).learn(code),
  needs: async (source) => (await engine()).needs(source),
}

describe('addresses', () => {
  it('finds the code in every kind of address', () => {
    for (const link of [
      'https://www.tradingview.com/script/AbC123xy',
      'https://www.tradingview.com/script/AbC123xy-Some-Name-v1-1/?utm=1',
      'tradingview.com/script/AbC123xy#comments',
      'https://de.tradingview.com/script/AbC123xy-%D0%9A/',
      'https://www.tradingview.com/de/script/AbC123xy/',
    ])
      expect(codeIn(link), link).toBe('AbC123xy')
    for (const link of [
      'https://www.tradingview.com/chart/AbC123xy/',
      'https://nottradingview.com/script/AbC123xy/',
      'https://www.tradingview.com/script/../../etc/',
      'https://www.tradingview.com/script/',
      'AbC123xy',
    ])
      expect(codeIn(link), link).toBeNull()
  })

  it('asks only for names that can exist', () => {
    expect(['PUB;0a1b2c3d', 'STD;24h%Volume', 'USER;0a1b2c3d', 'PUB;', 'STD;a b'].map(plausible)).toEqual([true, true, false, false, false])
  })
})

const SOURCE = '//@version=6\nindicator("Made for a test", "Test", overlay=true)\nplot(close)'
const LIBRARY = '//@version=6\nlibrary("small")\nexport twice(float x) =>\n    x * 2'
const USES = '//@version=6\nimport Somebody/small/1 as s\nindicator("Uses a library")\nplot(s.twice(close))'

const block = (uuid: string, part: string, access = 1) =>
  `<script type="application/prs.init-data+json" nonce="x">${JSON.stringify({ a: { ssrIdeaData: { uuid, script: { script_id_part: part, access }, user: { username: 'somebody' } } } })}</script>`

/** What the Worker passes on. */
const site: Record<string, () => Response> = {}
const asked: string[] = []
vi.stubGlobal('fetch', async (path: string) => {
  asked.push(path)
  return site[decodeURIComponent(path)]?.() ?? new Response('', { status: 404 })
})
const code = (source: string, version: string, extra = {}) =>
  Response.json({ scriptName: 'From the site', scriptAccess: 'open_no_auth', source, version, extra })

describe('scripts in the browser', () => {
  let shelf: Shelf
  beforeEach(() => {
    saved.clear()
    asked.length = 0
    for (const key of Object.keys(site)) delete site[key]
    shelf = new Shelf(new TradingView(), reader)
  })

  it('reads the script that the page is for', () => {
    const page = `<html>${block('other', 'PUB;1')}${block('mine', 'PUB;2')}</html>`
    expect(ideaIn(page, 'mine')?.['script']).toMatchObject({ script_id_part: 'PUB;2' })
    expect(ideaIn(page, 'nobody')).toBeNull()
  })

  it('keeps pasted code, replaces it, removes it and brings it back', async () => {
    const changes = vi.fn()
    shelf.onChange(changes)
    const first = await shelf.add({ source: SOURCE })
    expect(first).toMatchObject({ name: 'Made for a test', short: 'Test', version: '' })
    const second = await shelf.add({ source: SOURCE.replace('Made', 'Changed'), id: first.id })
    expect(second.id).toBe(first.id)
    expect(second.made).toBeGreaterThan(first.made)
    expect((await shelf.list()).map((s) => s.name)).toEqual(['Changed for a test'])
    await shelf.remove(first.id)
    expect(await shelf.list()).toEqual([])
    await expect(shelf.get(first.id)).rejects.toMatchObject({ status: 404 })
    await shelf.restore(first.id)
    expect((await shelf.get(first.id)).source).toContain('Changed')
    expect(changes).toHaveBeenCalledTimes(4)
    await expect(shelf.add({ source: '//@version=6\nindicator("x"' })).rejects.toMatchObject({ status: 422 })
  })

  it('follows a link and brings the libraries along', async () => {
    site['/tradingview/page/AbC123xy?'] = () => new Response(block('AbC123xy', 'PUB;aa11'))
    site['/tradingview/code?part=PUB;aa11&version=last'] = () => code(USES, '2.0')
    site['/tradingview/libraries?path=Somebody/small/1'] = () => Response.json([{ libId: 'Somebody/small/1', scriptIdPart: 'PUB;bb22', version: '1.0' }])
    site['/tradingview/code?part=PUB;bb22&version=1.0'] = () => code(LIBRARY, '1.0', { kind: 'library' })
    const script = await shelf.add({ link: 'https://www.tradingview.com/script/AbC123xy-Uses/' })
    expect(script).toMatchObject({ name: 'Uses a library', author: 'somebody', link: 'https://www.tradingview.com/script/AbC123xy/', version: '2.0' })
    expect((await shelf.get(script.id)).libraries).toEqual({ 'Somebody/small/1': LIBRARY })
    // The same place gives the same id, here and on the server.
    expect((await shelf.add({ part: 'PUB;aa11', author: 'somebody', link: '' })).id).toBe(script.id)
    expect(await shelf.renew(script.id)).toBeNull()
    site['/tradingview/code?part=PUB;aa11&version=last'] = () => code(SOURCE, '3.0')
    expect(await shelf.renew(script.id)).toMatchObject({ id: script.id, version: '3.0', name: 'Made for a test' })
  })

  it('says why a script cannot come', async () => {
    const add = (link: string) => shelf.add({ link }).then(String, (e: { status: number }) => e.status)
    expect(await add('https://www.tradingview.com/chart/x')).toBe(404)
    expect(await add('https://www.tradingview.com/script/Gone1234/')).toBe(404)
    site['/tradingview/page/Closed12?'] = () => new Response(block('Closed12', 'PUB;cc', 2))
    expect(await add('https://www.tradingview.com/script/Closed12/')).toBe(422)
    site['/tradingview/page/Changed1?'] = () => new Response('<html>')
    expect(await add('https://www.tradingview.com/script/Changed1/')).toBe(502)
    asked.length = 0
    shelf.fetching = false
    expect(await add('https://www.tradingview.com/script/Closed12/')).toBe(403)
    expect(asked).toEqual([])
  })

  it('shows its own scripts first, then those of others', async () => {
    const own = (scriptName: string, kind = 'study') => ({ scriptName, scriptAccess: 'open_no_auth', scriptIdPart: `STD;${scriptName.length}`, extra: { kind } })
    site['/tradingview/standard?'] = () => Response.json([own('Big Trend'), own('Trend'), own('Other'), own('Trend tools', 'library')])
    site['/tradingview/search?search=trend'] = () =>
      Response.json({ results: [{ imageUrl: 'Pub12345', scriptName: 'My trend', scriptIdPart: 'PUB;1', access: 3, agreeCount: 7, author: { username: 'me' } }] })
    expect((await shelf.find('trend')).map((f) => [f.name, f.open, f.likes])).toEqual([
      ['Trend', true, 0],
      ['Big Trend', true, 0],
      ['My trend', false, 7],
    ])
  })
})
