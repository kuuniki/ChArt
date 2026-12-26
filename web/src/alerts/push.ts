import { signal } from '@preact/signals'
import { api } from '../data/api'
import { inIphoneApp } from '../lib/shell'
import type { PushDevice } from './types'

/** What stands between this browser and its notifications. */
export type PushState = 'on' | 'off' | 'app' | 'home-screen' | 'old-ios' | 'https' | 'blocked' | 'unsupported'

export interface Surroundings {
  userAgent: string
  touchPoints: number
  /** Opened from the Home Screen or installed as an app. */
  standalone: boolean
  secure: boolean
  hasPush: boolean
  permission: NotificationPermission | null
}

function surroundings(): Surroundings {
  const nav = navigator as Navigator & { standalone?: boolean }
  return {
    userAgent: nav.userAgent,
    touchPoints: nav.maxTouchPoints,
    standalone: nav.standalone === true || matchMedia('(display-mode: standalone)').matches,
    secure: isSecureContext,
    hasPush: 'serviceWorker' in nav && 'PushManager' in window && 'Notification' in window,
    permission: 'Notification' in window ? Notification.permission : null,
  }
}

/** iPads pretend to be Macs, but no Mac has a touch screen. */
const isApple = (s: Surroundings): boolean =>
  /iPhone|iPad|iPod/.test(s.userAgent) || (s.userAgent.includes('Macintosh') && s.touchPoints > 1)

/** iOS gained notifications for web apps in 16.4. Unknown versions count as new. */
function tooOld(userAgent: string): boolean {
  // Newer iOS freezes the "OS" number, so Safari's own version goes first.
  const match = /Version\/(\d+)\.(\d+)/.exec(userAgent) ?? /OS (\d+)_(\d+)/.exec(userAgent)
  if (!match) return false
  const [major, minor] = [Number(match[1]), Number(match[2])]
  return major < 16 || (major === 16 && minor < 4)
}

export function judge(s: Surroundings): Exclude<PushState, 'on'> {
  // Apple gives web pages notifications from the Home Screen only, not inside an app.
  if (inIphoneApp(s.userAgent)) return 'app'
  if (!s.secure) return 'https'
  if (isApple(s) && tooOld(s.userAgent)) return 'old-ios'
  if (isApple(s) && !s.standalone) return 'home-screen'
  if (!s.hasPush) return 'unsupported'
  return s.permission === 'denied' ? 'blocked' : 'off'
}

/** What to do about it, step by step. */
export function helpFor(state: PushState, userAgent = navigator.userAgent): { title: string; steps: string[] } | null {
  const device = /iPhone|iPod/.test(userAgent) ? 'iPhone' : 'iPad'
  const apple = /iPhone|iPad|iPod|Macintosh/.test(userAgent)
  switch (state) {
    case 'app':
      return {
        title: 'The iPhone app cannot get notifications yet. Your Home Screen icon can.',
        steps: [
          'Open Wickit’s address in Safari, tap Share, then Add to Home Screen.',
          'Open it from that icon and switch notifications on there.',
        ],
      }
    case 'home-screen': {
      const share = userAgent.includes('FxiOS')
        ? 'Tap the Share button in the address bar.'
        : 'Tap the Share button. If you do not see it, open the page menu first.'
      return {
        title: `Add Wickit to your Home Screen first. ${device} only allows notifications from there.`,
        steps: [share, 'Choose Add to Home Screen. Keep Open as Web App on, then tap Add.', 'Open Wickit from its new icon and come back to this screen.'],
      }
    }
    case 'old-ios':
      return { title: `This ${device} needs iOS 16.4 or newer.`, steps: ['Open Settings, General, Software Update.'] }
    case 'https':
      return {
        title: 'Notifications need the secure address.',
        steps: ['Open Wickit with the address that starts with https. Tailscale Serve shows it.'],
      }
    case 'blocked':
      return {
        title: 'Notifications are blocked for Wickit.',
        steps:
          apple && !userAgent.includes('Macintosh')
            ? ['Open Settings, Notifications, Wickit.', 'Turn on Allow Notifications, then come back.']
            : ['Click the icon to the left of the address.', 'Allow notifications, then reload the page.'],
      }
    case 'unsupported':
      return {
        title: 'This browser cannot show notifications.',
        steps: ['Use a current Firefox, Chrome, Edge or Safari, and not a private window.'],
      }
    default:
      return null
  }
}

/** The name in the list of devices. */
export function deviceName(s: Pick<Surroundings, 'userAgent' | 'touchPoints'> = { userAgent: navigator.userAgent, touchPoints: navigator.maxTouchPoints }): string {
  const ua = s.userAgent
  if (/iPhone|iPod/.test(ua)) return 'iPhone'
  if (/iPad/.test(ua) || (ua.includes('Macintosh') && s.touchPoints > 1)) return 'iPad'
  const browser = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : 'Browser'
  const system = /Android/.test(ua) ? 'Android' : /Windows/.test(ua) ? 'Windows' : /Macintosh/.test(ua) ? 'Mac' : /Linux/.test(ua) ? 'Linux' : ''
  return system ? `${browser} on ${system}` : browser
}

export const pushState = signal<PushState | null>(null)
export const devices = signal<PushDevice[]>([])
/** Which of the devices is this one. */
export const thisDevice = signal<string | null>(null)

async function worker(): Promise<ServiceWorkerRegistration> {
  // `ready` never settles when no worker is registered, as in the dev server.
  let timer = 0
  const late = new Promise<never>((_, reject) => {
    timer = window.setTimeout(() => reject(new Error('The app is still starting. Reload it and try again.')), 10000)
  })
  try {
    return await Promise.race([navigator.serviceWorker.ready, late])
  } finally {
    clearTimeout(timer)
  }
}

async function current(): Promise<PushSubscription | null> {
  // Not `ready`: a status line must not wait ten seconds.
  return (await (await navigator.serviceWorker.getRegistration())?.pushManager.getSubscription()) ?? null
}

export async function loadDevices(): Promise<void> {
  devices.value = (await api.push()).devices
}

/**
 * Runs once per start and whenever the screen opens. Tells the server about this device again, in
 * case it lost the subscription or has a new key.
 */
export async function checkPush(): Promise<void> {
  const verdict = judge(surroundings())
  if (verdict !== 'off') {
    pushState.value = verdict
    return
  }
  if (Notification.permission === 'granted' && (await current())) {
    pushState.value = 'on'
    if (!thisDevice.peek()) await subscribe(await worker())
  } else pushState.value = 'off'
}

/** Call it straight from a click or tap; browsers refuse the question otherwise. */
export async function turnOn(): Promise<void> {
  // Nothing may be awaited before this line: Safari would forget the tap.
  const permission = await Notification.requestPermission()
  if (permission === 'granted') {
    await subscribe(await worker())
    pushState.value = 'on'
  } else pushState.value = judge(surroundings())
  await loadDevices()
}

export async function turnOff(): Promise<void> {
  await (await current())?.unsubscribe()
  pushState.value = 'off'
  const id = thisDevice.peek()
  thisDevice.value = null
  if (id) await api.removeDevice(id)
  await loadDevices()
}

async function subscribe(registration: ServiceWorkerRegistration): Promise<void> {
  const { publicKey } = await api.push()
  let subscription = await registration.pushManager.getSubscription()
  let old: string | undefined
  if (subscription && !sameKey(subscription.options.applicationServerKey, publicKey)) {
    // Made for an earlier server key; the notification service would refuse our messages.
    old = subscription.endpoint
    await subscription.unsubscribe()
    subscription = null
  }
  subscription ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: publicKey })
  const saved = await api.addDevice(deviceName(), subscription.toJSON(), old)
  thisDevice.value = saved.id
}

/** Browsers that hide the key get the benefit of the doubt. */
export function sameKey(now: ArrayBuffer | null, wanted: string): boolean {
  if (!now) return true
  const text = btoa(String.fromCharCode(...new Uint8Array(now)))
  return text.replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '') === wanted.replaceAll('=', '')
}
