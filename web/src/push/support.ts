export interface PushEnvironment {
  userAgent: string
  maxTouchPoints: number
  /** Opened from the Home Screen or installed as an app. */
  standalone: boolean
  secure: boolean
  hasPush: boolean
  permission: NotificationPermission | null
}

export type PushSupport =
  | 'ready'
  | 'needs-home-screen'
  | 'needs-ios-update'
  | 'needs-https'
  | 'blocked'
  | 'unsupported'

export interface PushHelp {
  title: string
  /** Shown as a numbered list. */
  steps: string[]
}

export function pushEnvironment(w: Window & typeof globalThis = window): PushEnvironment {
  const nav = w.navigator as Navigator & { standalone?: boolean }
  return {
    userAgent: nav.userAgent,
    maxTouchPoints: nav.maxTouchPoints,
    standalone: nav.standalone === true || w.matchMedia('(display-mode: standalone)').matches,
    secure: w.isSecureContext,
    hasPush: 'serviceWorker' in nav && 'PushManager' in w && 'Notification' in w,
    permission: 'Notification' in w ? w.Notification.permission : null,
  }
}

/** iPads pretend to be Macs, but no Mac has a touch screen. */
export function isApplePhoneOrTablet(env: PushEnvironment): boolean {
  return /iPhone|iPad|iPod/.test(env.userAgent) || (env.userAgent.includes('Macintosh') && env.maxTouchPoints > 1)
}

/** iOS gained Web Push in 16.4. Unknown versions count as new. */
function tooOld(userAgent: string): boolean {
  // Newer iOS freezes the "OS" number, so Safari's own version goes first.
  const match = /Version\/(\d+)\.(\d+)/.exec(userAgent) ?? /OS (\d+)_(\d+)/.exec(userAgent)
  if (!match) return false
  const [major, minor] = [Number(match[1]), Number(match[2])]
  return major < 16 || (major === 16 && minor < 4)
}

export function pushSupport(env: PushEnvironment): PushSupport {
  if (!env.secure) return 'needs-https'
  const apple = isApplePhoneOrTablet(env)
  if (apple && tooOld(env.userAgent)) return 'needs-ios-update'
  if (apple && !env.standalone) return 'needs-home-screen'
  if (!env.hasPush) return 'unsupported'
  return env.permission === 'denied' ? 'blocked' : 'ready'
}

export function pushHelp(support: PushSupport, env: PushEnvironment): PushHelp {
  const apple = isApplePhoneOrTablet(env)
  const device = /iPhone|iPod/.test(env.userAgent) ? 'iPhone' : 'iPad'
  switch (support) {
    case 'ready':
      return {
        title: 'Get alerts on this device',
        steps: ['Tap Turn on.', 'Tap Allow when asked.'],
      }
    case 'needs-home-screen':
      return {
        title: `Add Wickline to your ${device} Home Screen`,
        steps: [
          `${device} only sends notifications from apps on the Home Screen.`,
          'Tap the Share button. If you do not see it, tap the three dots first.',
          'Choose Add to Home Screen, keep Open as Web App on if it is shown, then tap Add.',
          'Open Wickline from its new icon and turn on alerts there.',
        ],
      }
    case 'needs-ios-update':
      return {
        title: `Update your ${device}`,
        steps: ['Notifications need version 16.4 or newer.', 'Open Settings, General, Software Update.'],
      }
    case 'needs-https':
      return {
        title: 'Open Wickline with its secure address',
        steps: ['Notifications only work on an address that starts with https.', 'Use the one that Tailscale Serve shows.'],
      }
    case 'blocked':
      return {
        title: 'Notifications are blocked',
        steps: apple
          ? ['Open Settings, Notifications, Wickline.', 'Turn on Allow Notifications, then come back.']
          : ['Click the icon left of the address.', 'Allow notifications, then reload the page.'],
      }
    case 'unsupported':
      return {
        title: 'This browser cannot show alerts',
        steps: ['Use a current Chrome, Edge, Firefox or Safari.', 'Private windows do not support notifications.'],
      }
  }
}
