/** The server side of push. The default talks to `/api/push`; tests pass their own. */
export interface PushApi {
  /** The VAPID public key, base64url. */
  publicKey(): Promise<string>
  save(subscription: PushSubscriptionJSON): Promise<void>
  remove(endpoint: string): Promise<void>
}

async function call(path: string, method: string, body?: unknown): Promise<Response> {
  const init: RequestInit = { method, headers: { Accept: 'application/json' }, signal: AbortSignal.timeout(20000) }
  if (body !== undefined) {
    init.headers = { Accept: 'application/json', 'Content-Type': 'application/json' }
    init.body = JSON.stringify(body)
  }
  const response = await fetch(path, init)
  if (!response.ok) {
    const said = ((await response.json().catch(() => null)) as { error?: unknown } | null)?.error
    throw new Error(typeof said === 'string' ? said : `The server answered with error ${response.status}.`)
  }
  return response
}

/**
 * `GET /api/push` gives `{publicKey}`, `POST /api/push/subscriptions` takes
 * `PushSubscription.toJSON()`, `DELETE /api/push/subscriptions` takes `{endpoint}`.
 */
export const pushApi: PushApi = {
  publicKey: async () => {
    const { publicKey } = (await (await call('/api/push', 'GET')).json()) as { publicKey?: unknown }
    if (typeof publicKey !== 'string') throw new Error('The server has no notification key yet.')
    return publicKey
  },
  save: async (subscription) => void (await call('/api/push/subscriptions', 'POST', subscription)),
  remove: async (endpoint) => void (await call('/api/push/subscriptions', 'DELETE', { endpoint })),
}
