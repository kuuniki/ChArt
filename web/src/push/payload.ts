/** What the server puts in a push message (`PushMessage` in crates/alerts). */
export interface AlertPush {
  tag: string
  title: string
  body: string
  /** Same-origin path with query, for example `/?symbol=coinbase%3ABTC-USD&tf=15m&alert=a1`. */
  url: string
  /** Unix seconds. */
  at: number
}

const FALLBACK = { title: 'Wickline alert', body: 'Open Wickline to see it.' }

/**
 * Never throws and never comes back empty: iOS withdraws permission from apps that receive a
 * push without showing a notification.
 */
export function readPush(text: string | null, origin: string): AlertPush {
  let raw: Record<string, unknown> = {}
  try {
    const parsed: unknown = JSON.parse(text ?? '')
    if (typeof parsed === 'object' && parsed !== null) raw = parsed as Record<string, unknown>
  } catch {
    // Shown as the fallback text.
  }
  const string = (key: string, otherwise: string) => {
    const value = raw[key]
    return typeof value === 'string' && value.trim() !== '' ? value : otherwise
  }
  return {
    tag: string('tag', 'wickline'),
    title: string('title', FALLBACK.title),
    body: string('body', FALLBACK.body),
    url: samePath(raw['url'], origin),
    at: typeof raw['at'] === 'number' && Number.isFinite(raw['at']) ? raw['at'] : Date.now() / 1000,
  }
}

/** The path of `url` if it stays on `origin`, else the start page. */
export function samePath(url: unknown, origin: string): string {
  if (typeof url !== 'string') return '/'
  try {
    const target = new URL(url, origin)
    return target.origin === origin ? target.pathname + target.search + target.hash : '/'
  } catch {
    return '/'
  }
}
