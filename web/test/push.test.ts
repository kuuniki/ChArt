import { afterEach, describe, expect, it, vi } from 'vitest'
import type { PushApi } from '../src/push/api'
import { readPush, samePath } from '../src/push/payload'
import { disablePush, enablePush, onAlertOpened, pushStatus, refreshPush, sameKey } from '../src/push/subscribe'
import { pushHelp, pushSupport, type PushEnvironment } from '../src/push/support'
import { installPush, type WorkerScope } from '../src/push/worker'

const ORIGIN = 'https://wickline.example.ts.net'
const IPHONE =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1'
const MAC =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15'
const CHROME = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36'

afterEach(() => vi.unstubAllGlobals())

describe('payload', () => {
  it('reads a server message', () => {
    const push = { tag: 'a:1', title: 'BTC-USD 15m', body: 'Up', url: '/?symbol=x&tf=15m', at: 5 }
    expect(readPush(JSON.stringify(push), ORIGIN)).toEqual(push)
  })

  it('always has something to show', () => {
    for (const text of [null, '', 'hello', '[]', 'null', '{"title":"","body":7}']) {
      const push = readPush(text, ORIGIN)
      expect(push.title).toBe('Wickline alert')
      expect(push.body).not.toBe('')
      expect(push.url).toBe('/')
    }
  })

  it('never leaves the app', () => {
    expect(samePath(`${ORIGIN}/a?b#c`, ORIGIN)).toBe('/a?b#c')
    for (const url of ['https://evil.example/', '//evil.example/x', 'javascript:alert(1)', 'http://[', 3, undefined]) {
      expect(samePath(url, ORIGIN)).toBe('/')
    }
  })
})

describe('support', () => {
  const env = (over: Partial<PushEnvironment>): PushEnvironment => ({
    userAgent: CHROME,
    maxTouchPoints: 0,
    standalone: false,
    secure: true,
    hasPush: true,
    permission: 'default',
    ...over,
  })

  it.each([
    ['desktop', {}, 'ready'],
    ['blocked desktop', { permission: 'denied' }, 'blocked'],
    ['old browser', { hasPush: false, permission: null }, 'unsupported'],
    ['plain http', { secure: false, hasPush: false }, 'needs-https'],
    ['iPhone in Safari', { userAgent: IPHONE, maxTouchPoints: 5, hasPush: false, permission: null }, 'needs-home-screen'],
    ['iPhone from the Home Screen', { userAgent: IPHONE, maxTouchPoints: 5, standalone: true }, 'ready'],
    [
      'iPhone on 16.3',
      { userAgent: IPHONE.replace('18_6', '16_3').replace('26.0', '16.3'), hasPush: false },
      'needs-ios-update',
    ],
    ['iPhone app without a Safari version', { userAgent: IPHONE.replace('Version/26.0 ', ''), standalone: true }, 'ready'],
    ['iPad posing as a Mac', { userAgent: MAC, maxTouchPoints: 5, hasPush: false, permission: null }, 'needs-home-screen'],
    ['Mac', { userAgent: MAC }, 'ready'],
  ] as const)('%s', (_name, over, expected) => {
    expect(pushSupport(env(over))).toBe(expected)
  })

  it('names the device and explains the Home Screen', () => {
    const phone = pushHelp('needs-home-screen', env({ userAgent: IPHONE }))
    expect(phone.title).toContain('iPhone Home Screen')
    expect(phone.steps.join(' ')).toMatch(/Share.*Add to Home Screen/)
    expect(pushHelp('needs-home-screen', env({ userAgent: MAC, maxTouchPoints: 5 })).title).toContain('iPad')
  })
})

describe('service worker', () => {
  type Page = { visibilityState: 'visible' | 'hidden'; focus: () => Promise<Page>; postMessage: ReturnType<typeof vi.fn> }

  function setup(pages: Page[] = []) {
    const listeners = new Map<string, (event: never) => void>()
    const scope = {
      location: { origin: ORIGIN },
      registration: {
        showNotification: vi.fn(async () => {}),
        pushManager: { subscribe: vi.fn(async () => subscription('https://push/new')) },
      },
      clients: { matchAll: vi.fn(async () => pages), openWindow: vi.fn(async () => null) },
      addEventListener: (type: string, listener: (event: never) => void) => listeners.set(type, listener),
    }
    const api = fakeApi()
    installPush(scope as unknown as WorkerScope, api)
    const fire = async (type: string, event: object) => {
      let work: Promise<unknown> | undefined
      listeners.get(type)?.({ ...event, waitUntil: (p: Promise<unknown>) => (work = p) } as never)
      expect(work).toBeDefined()
      await work
    }
    return { scope, api, fire }
  }

  const page = (visibilityState: 'visible' | 'hidden', focuses = true): Page => {
    const it: Page = {
      visibilityState,
      focus: async () => {
        if (!focuses) throw new Error('InvalidAccessError')
        return it
      },
      postMessage: vi.fn(),
    }
    return it
  }

  it('shows every push, readable or not', async () => {
    const { scope, fire } = setup()
    const push = { tag: 'a:1', title: 'BTC', body: 'Up', url: '/?alert=a', at: 5 }
    await fire('push', { data: { text: () => JSON.stringify(push) } })
    expect(scope.registration.showNotification).toHaveBeenCalledWith(
      'BTC',
      expect.objectContaining({ body: 'Up', tag: 'a:1', timestamp: 5000, data: { url: '/?alert=a' } }),
    )
    await fire('push', { data: null })
    await fire('push', {
      data: {
        text: () => {
          throw new Error('bad')
        },
      },
    })
    expect(scope.registration.showNotification).toHaveBeenCalledTimes(3)
  })

  const tap = (url: unknown) => ({ notification: { data: { url }, close: vi.fn() } })

  it('reuses the visible window', async () => {
    const [hidden, visible] = [page('hidden'), page('visible')]
    const { scope, fire } = setup([hidden, visible])
    const event = tap('/?alert=a')
    await fire('notificationclick', event)
    expect(event.notification.close).toHaveBeenCalled()
    expect(visible.postMessage).toHaveBeenCalledWith({ type: 'wickline-open', url: '/?alert=a' })
    expect(hidden.postMessage).not.toHaveBeenCalled()
    expect(scope.clients.openWindow).not.toHaveBeenCalled()
  })

  it('opens a window when there is none or it will not focus', async () => {
    for (const pages of [[], [page('hidden', false)]]) {
      const { scope, fire } = setup(pages)
      await fire('notificationclick', tap('/?alert=a'))
      expect(scope.clients.openWindow).toHaveBeenCalledWith('/?alert=a')
      await fire('notificationclick', tap('https://evil.example/'))
      expect(scope.clients.openWindow).toHaveBeenLastCalledWith('/')
    }
  })

  it('renews a subscription the browser replaced', async () => {
    const { scope, api, fire } = setup()
    await fire('pushsubscriptionchange', { oldSubscription: subscription('https://push/old') })
    expect(scope.registration.pushManager.subscribe).toHaveBeenCalledWith({
      userVisibleOnly: true,
      applicationServerKey: 'AQID',
    })
    expect(api.save).toHaveBeenCalledWith({ endpoint: 'https://push/new' })
    expect(api.remove).toHaveBeenCalledWith('https://push/old')
  })
})

function subscription(endpoint: string, key = [1, 2, 3]) {
  return {
    endpoint,
    options: { applicationServerKey: new Uint8Array(key).buffer },
    toJSON: () => ({ endpoint }),
    unsubscribe: vi.fn(async () => true),
  }
}

function fakeApi() {
  return {
    publicKey: vi.fn(async () => 'AQID'),
    save: vi.fn<PushApi['save']>(async () => {}),
    remove: vi.fn<PushApi['remove']>(async () => {}),
  }
}

describe('subscribing', () => {
  function browser(over: {
    permission?: NotificationPermission
    answer?: NotificationPermission
    existing?: ReturnType<typeof subscription> | null
    userAgent?: string
    standalone?: boolean
  }) {
    const state = { existing: over.existing ?? null }
    const pushManager = {
      getSubscription: vi.fn(async () => state.existing),
      subscribe: vi.fn(async () => (state.existing = subscription('https://push/new'))),
    }
    const messages = new EventTarget()
    const worker = { pushManager }
    const notification = {
      permission: over.permission ?? 'default',
      requestPermission: vi.fn(async () => (notification.permission = over.answer ?? 'granted')),
    }
    const navigator = {
      userAgent: over.userAgent ?? CHROME,
      maxTouchPoints: 0,
      standalone: over.standalone ?? false,
      serviceWorker: Object.assign(messages, {
        ready: Promise.resolve(worker),
        getRegistration: async () => worker,
        startMessages: vi.fn(),
      }),
    }
    const window = {
      navigator,
      isSecureContext: true,
      matchMedia: () => ({ matches: false }),
      PushManager: class {},
      Notification: notification,
      setTimeout,
    }
    vi.stubGlobal('window', window)
    vi.stubGlobal('navigator', navigator)
    vi.stubGlobal('Notification', notification)
    vi.stubGlobal('location', { origin: ORIGIN })
    return { pushManager, notification, messages }
  }

  it('asks at once, subscribes and tells the server', async () => {
    const { pushManager, notification } = browser({})
    const api = fakeApi()
    expect((await pushStatus()).state).toBe('off')
    const result = enablePush(api)
    expect(notification.requestPermission).toHaveBeenCalled()
    expect(await result).toEqual({ state: 'on' })
    expect(pushManager.subscribe).toHaveBeenCalledWith({ userVisibleOnly: true, applicationServerKey: 'AQID' })
    expect(api.save).toHaveBeenCalledWith({ endpoint: 'https://push/new' })
    expect(await pushStatus()).toEqual({ state: 'on' })
  })

  it('explains the Home Screen instead of asking on an iPhone browser tab', async () => {
    const { notification } = browser({ userAgent: IPHONE })
    const result = await enablePush(fakeApi())
    expect(result.state === 'needs-action' && result.help.title).toContain('Home Screen')
    expect(notification.requestPermission).not.toHaveBeenCalled()
  })

  it('handles a refused or dismissed question', async () => {
    browser({ answer: 'denied' })
    const refused = await enablePush(fakeApi())
    expect(refused.state === 'needs-action' && refused.help.title).toContain('blocked')
    browser({ answer: 'default' })
    expect((await enablePush(fakeApi())).state).toBe('off')
  })

  it('replaces a subscription made for another server key', async () => {
    const old = subscription('https://push/old', [9, 9])
    const { pushManager } = browser({ permission: 'granted', existing: old })
    const api = fakeApi()
    await refreshPush(api)
    expect(old.unsubscribe).toHaveBeenCalled()
    expect(api.remove).toHaveBeenCalledWith('https://push/old')
    expect(pushManager.subscribe).toHaveBeenCalledTimes(1)

    const good = subscription('https://push/good')
    const again = browser({ permission: 'granted', existing: good })
    await refreshPush(api)
    expect(again.pushManager.subscribe).not.toHaveBeenCalled()
    expect(api.save).toHaveBeenLastCalledWith({ endpoint: 'https://push/good' })
  })

  it('does not turn alerts on by itself', async () => {
    const { pushManager } = browser({})
    const api = fakeApi()
    await refreshPush(api)
    expect(pushManager.subscribe).not.toHaveBeenCalled()
    expect(api.save).not.toHaveBeenCalled()
  })

  it('turns off even when the server cannot be reached', async () => {
    const existing = subscription('https://push/x')
    browser({ permission: 'granted', existing })
    const api = fakeApi()
    api.remove.mockRejectedValue(new Error('offline'))
    await disablePush(api)
    expect(existing.unsubscribe).toHaveBeenCalled()
  })

  it('compares keys', () => {
    const key = new Uint8Array([251, 255, 1]).buffer
    expect(sameKey(key, '-_8B')).toBe(true)
    expect(sameKey(key, '-_8C')).toBe(false)
    expect(sameKey(null, 'x')).toBe(true)
  })

  it('hands taps to the app', () => {
    const { messages } = browser({})
    const open = vi.fn()
    const stop = onAlertOpened(open)
    messages.dispatchEvent(new MessageEvent('message', { data: { type: 'wickline-open', url: '/?alert=a' } }))
    messages.dispatchEvent(new MessageEvent('message', { data: { type: 'other' } }))
    messages.dispatchEvent(new MessageEvent('message', { data: null }))
    stop()
    messages.dispatchEvent(new MessageEvent('message', { data: { type: 'wickline-open', url: '/' } }))
    expect(open.mock.calls).toEqual([['/?alert=a']])
  })
})
