import type { PushApi } from './api.ts'
import { readPush, samePath } from './payload.ts'

/** Message from the service worker to an open page after a tap on a notification. */
export interface OpenRequest {
  type: 'wickline-open'
  url: string
}

// The project compiles against the DOM types, which lack the service worker ones.
interface Waits {
  waitUntil(work: Promise<unknown>): void
}
export interface PushEventLike extends Waits {
  data: { text(): string } | null
}
export interface ClickEventLike extends Waits {
  notification: { data?: unknown; close(): void }
}
export interface ChangeEventLike extends Waits {
  oldSubscription?: PushSubscription | null
  newSubscription?: PushSubscription | null
}
interface PageClient {
  visibilityState: DocumentVisibilityState
  focus(): Promise<PageClient>
  postMessage(message: OpenRequest): void
}
export interface WorkerScope {
  location: { origin: string }
  registration: Pick<ServiceWorkerRegistration, 'showNotification' | 'pushManager'>
  clients: {
    matchAll(options: { type: 'window'; includeUncontrolled: boolean }): Promise<readonly PageClient[]>
    openWindow(url: string): Promise<unknown>
  }
  addEventListener(type: 'push', listener: (event: PushEventLike) => void): void
  addEventListener(type: 'notificationclick', listener: (event: ClickEventLike) => void): void
  addEventListener(type: 'pushsubscriptionchange', listener: (event: ChangeEventLike) => void): void
}

export function installPush(scope: WorkerScope, api: PushApi): void {
  scope.addEventListener('push', (event) => event.waitUntil(show(scope, event)))
  scope.addEventListener('notificationclick', (event) => event.waitUntil(open(scope, event)))
  scope.addEventListener('pushsubscriptionchange', (event) => event.waitUntil(renew(scope, api, event)))
}

function show(scope: WorkerScope, event: PushEventLike): Promise<void> {
  let text: string | null = null
  try {
    text = event.data?.text() ?? null
  } catch {
    // Shown as the fallback text.
  }
  const push = readPush(text, scope.location.origin)
  const options: NotificationOptions & { timestamp: number } = {
    body: push.body,
    // A resend has the same tag and replaces the first one without a second sound.
    tag: push.tag,
    icon: '/icon-192.png',
    timestamp: push.at * 1000,
    data: { url: push.url },
  }
  return scope.registration.showNotification(push.title, options)
}

/** Reuses an open window, so unsaved work in it survives; the page switches the chart itself. */
async function open(scope: WorkerScope, event: ClickEventLike): Promise<void> {
  event.notification.close()
  const data = event.notification.data as { url?: unknown } | null | undefined
  const url = samePath(data?.url, scope.location.origin)
  const pages = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const page = pages.find((p) => p.visibilityState === 'visible') ?? pages[0]
  if (page) {
    try {
      const focused = await page.focus()
      focused.postMessage({ type: 'wickline-open', url })
      return
    } catch {
      // The window went away or may not take focus.
    }
  }
  await scope.clients.openWindow(url)
}

/** The browser replaced the subscription on its own; without this, alerts would stop silently. */
async function renew(scope: WorkerScope, api: PushApi, event: ChangeEventLike): Promise<void> {
  const fresh =
    event.newSubscription ??
    (await scope.registration.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: await api.publicKey(),
    }))
  await api.save(fresh.toJSON())
  const old = event.oldSubscription?.endpoint
  if (old && old !== fresh.endpoint) await api.remove(old).catch(() => {})
}
