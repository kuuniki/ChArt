import { readFileSync } from 'node:fs'
import { createContext, runInContext } from 'node:vm'
import { describe, expect, it, vi } from 'vitest'
import { appears, conditionOf, endOf, grouped, indicatorChoices, keyOf, lineChoice, lineChoices, PRICE, readNumber, repeatOf, sentence, targetsFor, triggerOf, usualMessage, waitOf, withSaved, withWait } from '../src/alerts/draft'
import { deviceName, helpFor, judge, sameKey, type Surroundings } from '../src/alerts/push'
import type { Meta, Output } from '../src/indicators/types'
import type { Drawing } from '../src/draw/types'

const output = (id: string, name: string): Output => ({
  id, name, plot: 'line', color: '#fff', color_down: '#fff', coloring: 'solid', mark: null, by: null, tint: null, off: false,
  width: 0, dash: 'solid', base: 0, main: false, candle: null, message: '',
})
const metas: Record<string, Meta> = {
  ema: {
    id: 'ema', name: 'Exponential moving average', short: 'EMA', group: 'averages', pane: 'overlay', format: 'price',
    uses_volume: false, cumulative: false, upright: false, levels: [], fills: [], credit: null,
    params: [{ id: 'length', name: 'Length', type: 'int', default: 20, min: 1, max: 999 }],
    outputs: [output('ma', 'Average')],
  },
  macd: {
    id: 'macd', name: 'MACD', short: 'MACD', group: 'momentum', pane: 'separate', format: 'price',
    uses_volume: false, cumulative: false, upright: false, levels: [{ value: 0, name: 'Zero' }], fills: [], params: [], credit: null,
    outputs: [output('macd', 'MACD'), output('signal', 'Signal')],
  },
  'script:1': {
    id: 'script:1', name: 'Their own way', short: 'Own way', group: 'script', pane: 'overlay', format: 'price',
    uses_volume: false, cumulative: false, upright: false, levels: [], fills: [], credit: null,
    params: [{ id: 'i0', name: 'Fast', type: 'int', default: 9, min: 1, max: 999 }],
    outputs: [
      output('p0', 'Fast line'),
      { ...output('p1', 'Buy'), plot: 'mark' },
      { ...output('p2', 'Top'), plot: 'mark' },
      { ...output('p3', 'Ribbon'), plot: 'tint' },
      { ...output('a0', 'Buy'), plot: 'alert', message: '{{ticker}} goes up' },
      { ...output('alert', 'Any alert of the script'), plot: 'alert' },
    ],
  },
  trades: {
    id: 'script:2', name: 'Trades', short: 'Trades', group: 'script', pane: 'overlay', format: 'price',
    uses_volume: false, cumulative: false, upright: false, levels: [], fills: [], credit: null, params: [],
    outputs: [{ ...output('buy', 'Buy'), plot: 'mark' }],
  },
}
const configs = [
  { id: 'a', kind: 'ema', settings: {} },
  { id: 'b', kind: 'ema', settings: { length: 50 } },
  { id: 'c', kind: 'ema', settings: { length: 20 } },
  { id: 'd', kind: 'macd', settings: {} },
  { id: 'e', kind: 'from-the-future', settings: {} },
]
const hline: Drawing = {
  id: 'l1', kind: 'hline', points: [{ time: 0, price: 50000 }], text: '', locked: false, hidden: false,
  style: { color: '#ffffff', width: 1, line: 'solid' },
}

describe('what an alert can watch', () => {
  const plotted = indicatorChoices(configs, (k) => metas[k])
  const choices = [PRICE, ...plotted, lineChoice(hline, false, 0.01)]

  it('lists every line once, with all its settings', () => {
    expect(plotted.map((c) => c.label)).toEqual(['EMA 20', 'EMA 50', 'MACD', 'MACD Signal'])
    expect(plotted[0]!.operand).toEqual({ type: 'indicator', id: 'ema', params: { length: 20 }, output: 'ma', label: 'EMA 20' })
  })

  it('only compares lines on the same scale', () => {
    expect(targetsFor(PRICE, choices).map((c) => c.label)).toEqual(['EMA 20', 'EMA 50', 'Horizontal line at 50,000.00'])
    const macd = choices.find((c) => c.label === 'MACD')!
    expect(targetsFor(macd, choices).map((c) => c.label)).toEqual(['MACD Signal'])
  })

  it('keeps what a saved alert uses, also when it left the chart', () => {
    const condition = conditionOf(plotted[1]!.operand, 'up', plotted[0]!.operand)
    const again = withSaved([PRICE], condition)
    expect(again.map((c) => c.label)).toEqual(['Price', 'EMA 50', 'EMA 20'])
    expect(targetsFor(again[1]!, again).map((c) => c.label)).toEqual(['EMA 20'])
    expect(withSaved(choices, condition)).toHaveLength(choices.length)
  })

  it('tells lines of the same kind apart', () => {
    const trend = (id: string, a: number, b: number): Drawing => ({ ...hline, id, kind: 'trend', points: [{ time: a, price: 1 }, { time: b, price: 2 }] })
    const text: Drawing = { ...hline, id: 'n', kind: 'text' }
    const label = (all: Drawing[]) => lineChoices(all, false, 0.01, (t) => `day ${t}`).map((c) => c.label)
    expect(label([trend('a', 9, 4), hline, text])).toEqual(['Trend line', 'Horizontal line at 50,000.00'])
    expect(label([trend('a', 9, 4), trend('b', 5, 6)])).toEqual(['Trend line from day 4', 'Trend line from day 5'])
  })

  it('offers the signals of a script before its lines, and each only once', () => {
    const own = indicatorChoices([{ id: 's', kind: 'script:1', settings: { i0: 5 } }], (k) => metas[k])
    expect(own.map((c) => [c.label, c.signal?.message])).toEqual([
      ['Own way 5: Buy', '{{ticker}} goes up'],
      ['Own way 5: Any alert of the script', ''],
      ['Own way 5: Top', ''],
      ['Own way 5 Fast line', undefined],
    ])
    expect(own[0]!.operand).toMatchObject({ id: 'script:1', output: 'a0', params: { i0: 5 } })
    const all = [PRICE, ...plotted, ...own]
    expect(grouped(all).alone).toEqual([PRICE, ...plotted])
    expect(grouped(all).groups.map(([name, list]) => [name, list.length])).toEqual([['Own way 5', 4]])
    // A sign has no height that the price could cross.
    expect(targetsFor(PRICE, own).map((c) => c.label)).toEqual(['Own way 5 Fast line'])
    expect(own.map(usualMessage)).toEqual(['{{ticker}} goes up', 'The text that the script makes', '', ''])
  })

  it('knows the orders of a strategy from other signs', () => {
    const trade = indicatorChoices([{ id: 't', kind: 'trades', settings: {} }], (k) => metas[k])[0]!
    expect(trade.signal).toEqual({ message: '', order: true })
    const again = withSaved([PRICE], appears(trade.operand))
    expect(again.map((c) => [c.label, c.signal !== undefined])).toEqual([['Price', false], ['Trades: Buy', true]])
    expect(sentence({ condition: appears(trade.operand) })).toBe('Trades: Buy')
    expect(triggerOf(appears(trade.operand))).toBe('any')
  })

  it('knows a saved line again whatever the order of its settings', () => {
    const make = (params: Record<string, number>) => keyOf({ type: 'indicator', id: 'x', params, output: 'o', label: '' })
    expect(make({ a: 1, b: 2 })).toBe(make({ b: 2, a: 1 }))
  })
})

describe('words and numbers', () => {
  it.each([
    ['97500', 97500],
    ['97,500', 97500],
    ['1,097,500.25', 1097500.25],
    ['97500,5', 97500.5],
    [' .5 ', 0.5],
    ['-20', -20],
    ['', null],
    ['12abc', null],
    ['1.2.3', null],
    ['1e5', null],
  ])('reads %s', (text, number) => expect(readNumber(text)).toBe(number))

  it('says what an alert waits for', () => {
    const price = { type: 'price' } as const
    const rsi = { type: 'indicator', id: 'rsi', params: {}, output: 'rsi', label: 'RSI 14' } as const
    expect(sentence({ condition: conditionOf(price, 'up', { type: 'level', value: 50000 }) }, 0.01)).toBe('Crosses above 50,000.00')
    expect(sentence({ condition: conditionOf(rsi, 'below', { type: 'level', value: 30 }) }, 0.01)).toBe('RSI 14 is below 30')
    expect(sentence({ condition: conditionOf(price, 'any', lineChoice(hline, false, 1).operand) })).toBe('Crosses horizontal line')
  })
})

describe('notifications on this device', () => {
  const iphone = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/150.0 Mobile/15E148 Safari/604.1'
  const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15'
  const linux = 'Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0'
  const at = (patch: Partial<Surroundings>): Surroundings => ({
    userAgent: linux, touchPoints: 0, standalone: false, secure: true, hasPush: true, permission: 'default', ...patch,
  })

  it('says what is in the way', () => {
    expect(judge(at({}))).toBe('off')
    expect(judge(at({ secure: false }))).toBe('https')
    expect(judge(at({ permission: 'denied' }))).toBe('blocked')
    expect(judge(at({ hasPush: false }))).toBe('unsupported')
    expect(judge(at({ userAgent: iphone, hasPush: false }))).toBe('home-screen')
    expect(judge(at({ userAgent: iphone, standalone: true }))).toBe('off')
    expect(judge(at({ userAgent: iphone.replace('18_7', '16_3') }))).toBe('old-ios')
    expect(judge(at({ userAgent: mac, touchPoints: 5, hasPush: false }))).toBe('home-screen')
  })

  it('sends someone in the iPhone app to the Home Screen icon', () => {
    const app = 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 WickitApp/1.0'
    expect(judge(at({ userAgent: app, hasPush: false, permission: null }))).toBe('app')
    expect(helpFor('app', app)!.steps).toHaveLength(2)
    expect(deviceName({ userAgent: app, touchPoints: 5 })).toBe('iPhone')
  })

  it('explains the way that fits the browser', () => {
    expect(helpFor('home-screen', iphone)!.steps[0]).toContain('address bar')
    expect(helpFor('home-screen', iphone)!.title).toContain('iPhone')
    expect(helpFor('blocked', iphone)!.steps[0]).toContain('Settings, Notifications')
    expect(helpFor('blocked', linux)!.steps[0]).toContain('left of the address')
    expect(helpFor('off', linux)).toBeNull()
  })

  it('names devices', () => {
    expect(deviceName({ userAgent: iphone, touchPoints: 5 })).toBe('iPhone')
    expect(deviceName({ userAgent: mac, touchPoints: 5 })).toBe('iPad')
    expect(deviceName({ userAgent: mac, touchPoints: 0 })).toBe('Safari on Mac')
    expect(deviceName({ userAgent: linux, touchPoints: 0 })).toBe('Firefox on Linux')
  })

  it('notices a subscription for another key', () => {
    const key = new Uint8Array([251, 255, 1]).buffer
    expect(sameKey(key, '-_8B')).toBe(true)
    expect(sameKey(key, 'AAAA')).toBe(false)
    expect(sameKey(null, 'AAAA')).toBe(true)
  })
})

describe('the worker', () => {
  const origin = 'https://charts.example'
  function worker(pages: { visibilityState: string; focus: () => Promise<unknown>; postMessage: () => void }[] = []) {
    const listeners = new Map<string, (e: unknown) => void>()
    const scope = {
      addEventListener: (type: string, fn: (e: unknown) => void) => listeners.set(type, fn),
      location: { origin },
      registration: { showNotification: vi.fn(async () => {}), pushManager: { subscribe: vi.fn() } },
      clients: { matchAll: async () => pages, openWindow: vi.fn(async () => {}) },
      fetch: vi.fn(async (..._: unknown[]) => ({ json: async () => ({ publicKey: 'K' }) })),
      URL,
      Response,
    }
    const context = createContext({ ...scope, self: scope })
    runInContext(readFileSync(new URL('../public/sw.js', import.meta.url), 'utf8'), context)
    const run = async (type: string, event: object) => {
      let work: Promise<unknown> = Promise.resolve()
      listeners.get(type)!({ ...event, waitUntil: (p: Promise<unknown>) => (work = p) })
      await work
    }
    return { scope, run }
  }
  const push = (text: string) => ({ data: { json: () => JSON.parse(text) as unknown } })
  const plain = (x: unknown): unknown => JSON.parse(JSON.stringify(x))

  it('shows what the server sent', async () => {
    const { scope, run } = worker()
    const navigate = `${origin}/?symbol=coinbase%3ABTC-USD&tf=1h`
    await run('push', push(JSON.stringify({ web_push: 8030, notification: { title: 'BTC/USD', body: 'Up', tag: 'a:1', navigate } })))
    const [title, options] = scope.registration.showNotification.mock.calls[0] as unknown as [string, object]
    expect(title).toBe('BTC/USD')
    expect(plain(options)).toEqual({ body: 'Up', tag: 'a:1', icon: '/icon-192.png', data: { url: '/?symbol=coinbase%3ABTC-USD&tf=1h' } })
  })

  it('always shows something, and never leads to another site', async () => {
    const { scope, run } = worker()
    await run('push', push('not json'))
    await run('push', {})
    await run('push', push(JSON.stringify({ notification: { navigate: 'https://elsewhere.example/x' } })))
    const calls = plain(scope.registration.showNotification.mock.calls) as [string, { data: { url: string } }][]
    expect(calls.map(([title, o]) => [title, o.data.url])).toEqual(Array(3).fill(['Wickit alert', '/']))
  })

  it('uses the open window, and opens one when there is none', async () => {
    const close = vi.fn()
    const click = { notification: { close, data: { url: '/?symbol=a' } } }
    const page = { visibilityState: 'hidden', focus: vi.fn(), postMessage: vi.fn() }
    page.focus.mockResolvedValue(page)
    const open = worker([page])
    await open.run('notificationclick', click)
    expect(plain(page.postMessage.mock.calls)).toEqual([[{ type: 'wickit-open', url: '/?symbol=a' }]])
    expect(open.scope.clients.openWindow).not.toHaveBeenCalled()
    const none = worker()
    await none.run('notificationclick', click)
    expect(none.scope.clients.openWindow).toHaveBeenCalledWith('/?symbol=a')
    expect(close).toHaveBeenCalledTimes(2)
  })

  it('signs up again when the browser changes its address', async () => {
    const { scope, run } = worker()
    scope.registration.pushManager.subscribe.mockResolvedValue({ toJSON: () => ({ endpoint: 'new' }) })
    await run('pushsubscriptionchange', { oldSubscription: { endpoint: 'old' } })
    const [path, init] = scope.fetch.mock.calls[1] as unknown as [string, { body: string }]
    expect(path).toBe('/api/push/devices')
    expect(JSON.parse(init.body)).toEqual({ subscription: { endpoint: 'new' }, old: 'old' })
  })
})

describe('how often and how long', () => {
  it('keeps what was set, also when it is not in the list', () => {
    for (const r of [{ type: 'once' }, { type: 'oncePerBar' }, { type: 'every', cooldownSecs: 3600 }] as const) expect(repeatOf(waitOf(r))).toEqual(r)
    expect(withWait({ type: 'every', cooldownSecs: 3600 })).toHaveLength(6)
    expect(withWait({ type: 'every', cooldownSecs: 1200 }).at(-1)).toEqual(['1200', 'At most every 20 minutes'])
  })
  it('counts the end from now', () => {
    expect([endOf('never', 5, 100), endOf('kept', 5, 100), endOf('7', 5, 100.4)]).toEqual([null, 5, 100 + 7 * 86400])
  })
})
