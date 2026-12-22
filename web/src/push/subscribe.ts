import { pushApi, type PushApi } from './api.ts'
import { samePath } from './payload.ts'
import { pushEnvironment, pushHelp, pushSupport, type PushHelp } from './support.ts'
import type { OpenRequest } from './worker.ts'

/** `help` says in plain steps what the person has to do before alerts can work here. */
export type PushStatus = { state: 'on' } | { state: 'off'; help: PushHelp } | { state: 'needs-action'; help: PushHelp }

async function registration(): Promise<ServiceWorkerRegistration> {
  // `ready` never settles when no worker is registered, as in the dev server.
  let timer = 0
  const timeout = new Promise<never>((_, reject) => {
    timer = window.setTimeout(() => reject(new Error('The app is still starting. Reload it and try again.')), 10000)
  })
  try {
    return await Promise.race([navigator.serviceWorker.ready, timeout])
  } finally {
    clearTimeout(timer)
  }
}

export async function pushStatus(): Promise<PushStatus> {
  const env = pushEnvironment()
  const support = pushSupport(env)
  const help = pushHelp(support, env)
  if (support !== 'ready') return { state: 'needs-action', help }
  // Not `ready`: a status line must not wait ten seconds.
  const subscription = await (await navigator.serviceWorker.getRegistration())?.pushManager.getSubscription()
  return subscription && env.permission === 'granted' ? { state: 'on' } : { state: 'off', help }
}

/** Call it straight from a click or tap; browsers refuse the permission question otherwise. */
export async function enablePush(api: PushApi = pushApi): Promise<PushStatus> {
  const env = pushEnvironment()
  if (pushSupport(env) !== 'ready') return { state: 'needs-action', help: pushHelp(pushSupport(env), env) }
  // Nothing may be awaited before this line: Safari would forget the tap.
  const permission = await Notification.requestPermission()
  if (permission === 'denied') return { state: 'needs-action', help: pushHelp('blocked', env) }
  if (permission !== 'granted') return { state: 'off', help: pushHelp('ready', env) }
  await subscribe(await registration(), api)
  return { state: 'on' }
}

/**
 * Call it once per app start. Tells the server about this device again, in case it lost the
 * subscription or changed its key. Does nothing unless alerts are on here.
 */
export async function refreshPush(api: PushApi = pushApi): Promise<void> {
  if ((await pushStatus()).state === 'on') await subscribe(await registration(), api)
}

export async function disablePush(api: PushApi = pushApi): Promise<void> {
  const subscription = await (await navigator.serviceWorker.getRegistration())?.pushManager.getSubscription()
  if (!subscription) return
  await subscription.unsubscribe()
  // If this fails, the server learns it from the push service's "gone" answer.
  await api.remove(subscription.endpoint).catch(() => {})
}

async function subscribe(worker: ServiceWorkerRegistration, api: PushApi): Promise<void> {
  const key = await api.publicKey()
  let subscription = await worker.pushManager.getSubscription()
  if (subscription && !sameKey(subscription.options.applicationServerKey, key)) {
    // Made for an earlier server key; the push service would refuse our messages.
    const old = subscription.endpoint
    await subscription.unsubscribe()
    await api.remove(old).catch(() => {})
    subscription = null
  }
  subscription ??= await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key })
  await api.save(subscription.toJSON())
}

/** Browsers that hide the key get the benefit of the doubt. */
export function sameKey(current: ArrayBuffer | null, wanted: string): boolean {
  if (!current) return true
  const text = btoa(String.fromCharCode(...new Uint8Array(current)))
  return text.replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '') === wanted.replaceAll('=', '')
}

/** Calls `open` with a same-origin path when a notification is tapped while the app is open. */
export function onAlertOpened(open: (path: string) => void): () => void {
  if (!('serviceWorker' in navigator)) return () => {}
  const listen = (event: MessageEvent<OpenRequest | null>) => {
    if (event.data?.type === 'wickline-open') open(samePath(event.data.url, location.origin))
  }
  navigator.serviceWorker.addEventListener('message', listen)
  // Messages sent while the page was loading are held back until this.
  navigator.serviceWorker.startMessages()
  return () => navigator.serviceWorker.removeEventListener('message', listen)
}
