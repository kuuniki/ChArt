import type { Alert, AlertView, Firing, PushDevice } from '../alerts/types'
import type { Code, FoundScript, ScriptInfo, Wanted } from '../indicators/types'
import type { Timeframe } from '../lib/timeframe'
import type { CandlesResponse, Hours, KeyForm, KeyReport, MarketHours, ProviderInfo, Stored, SymbolInfo } from '../lib/types'

export class ApiError extends Error {
  readonly status: number
  readonly body: unknown
  constructor(status: number, message: string, body?: unknown) {
    super(message)
    this.status = status
    this.body = body
  }
}

const UNREACHABLE = 'Wickit did not answer. Check that Tailscale is connected on this device.'

async function call<T>(path: string, init: RequestInit = {}, patience = 20000): Promise<T> {
  const timeout = AbortSignal.timeout(patience)
  const signal = init.signal ? AbortSignal.any([init.signal, timeout]) : timeout
  let res: Response
  try {
    res = await fetch(path, { ...init, signal, headers: { Accept: 'application/json', ...init.headers } })
  } catch (error) {
    if (init.signal?.aborted) throw error
    throw new ApiError(0, UNREACHABLE)
  }
  if (res.status === 204) return undefined as T
  const body: unknown = await res.json().catch(() => null)
  if (res.ok) {
    if (body === null) throw new ApiError(res.status, 'Wickit sent an answer this app cannot read. Reload the page.')
    return body as T
  }
  const said = (body as { error?: unknown } | null)?.error
  throw new ApiError(res.status, typeof said === 'string' ? said : `The server answered with error ${res.status}.`, body)
}

const json = (method: string, body: unknown): RequestInit => ({
  method,
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify(body),
})

export const api = {
  me: () => call<{ login: string; name: string }>('/api/me'),
  providers: () => call<ProviderInfo[]>('/api/providers'),
  hours: () => call<MarketHours>('/api/hours'),
  symbols: (q: string, limit = 50, market?: Hours | null, signal?: AbortSignal) => {
    const query = new URLSearchParams({ q, limit: String(limit) })
    if (market) query.set('market', market)
    return call<SymbolInfo[]>(`/api/symbols?${query}`, signal ? { signal } : {})
  },
  candles: (symbol: string, tf: Timeframe, before: number | null, limit: number, signal?: AbortSignal) => {
    const query = new URLSearchParams({ symbol, tf, limit: String(limit) })
    if (before !== null) query.set('before', String(before))
    return call<CandlesResponse>(`/api/candles?${query}`, signal ? { signal } : {})
  },
  getState: (key: string) => call<Stored>(`/api/state/${encodeURIComponent(key)}`),
  putState: (key: string, rev: number, value: unknown, keepalive = false) =>
    call<{ rev: number }>(`/api/state/${encodeURIComponent(key)}`, { ...json('PUT', { rev, value }), keepalive }),
  keys: () => call<KeyForm[]>('/api/keys'),
  /** Tries the keys first and saves them only when they work. */
  saveKeys: (provider: string, fields: Record<string, string>) =>
    call<KeyReport>(`/api/keys/${provider}`, json('PUT', { fields })),
  testKeys: (provider: string) => call<KeyReport>(`/api/keys/${provider}/test`, { method: 'POST' }),
  removeKeys: (provider: string) => call<void>(`/api/keys/${provider}`, { method: 'DELETE' }),
  alerts: () => call<{ alerts: AlertView[]; log: Firing[] }>('/api/alerts'),
  saveAlert: (alert: Alert) => call<void>(`/api/alerts/${alert.id}`, json('PUT', alert)),
  switchAlert: (id: string, on: boolean) => call<void>(`/api/alerts/${id}/${on ? 'on' : 'off'}`, { method: 'POST' }),
  removeAlert: (id: string) => call<void>(`/api/alerts/${id}`, { method: 'DELETE' }),
  clearFired: () => call<void>('/api/alerts/log', { method: 'DELETE' }),
  scripts: () => call<{ fetching: boolean; scripts: ScriptInfo[] }>('/api/scripts'),
  script: (id: string) => call<Code & { made: number }>(`/api/scripts/${encodeURIComponent(id)}`),
  /** The server may have to get a script and several libraries from TradingView first. */
  addScript: (wanted: Wanted) => call<{ script: ScriptInfo }>('/api/scripts', json('POST', wanted), 90000),
  removeScript: (id: string) => call<void>(`/api/scripts/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  restoreScript: (id: string) => call<void>(`/api/scripts/${encodeURIComponent(id)}/restore`, { method: 'POST' }),
  findScripts: (q: string, signal: AbortSignal) => call<FoundScript[]>(`/api/scripts/find?${new URLSearchParams({ q })}`, { signal }),
  setFetching: (on: boolean) => call<void>('/api/scripts/fetching', json('PUT', { on })),
  push: () => call<{ publicKey: string; devices: PushDevice[] }>('/api/push'),
  /** `old` is the address this device had before; its entry goes. */
  addDevice: (name: string, subscription: PushSubscriptionJSON, old?: string) =>
    call<PushDevice>('/api/push/devices', json('POST', { name, subscription, old })),
  removeDevice: (id: string) => call<void>(`/api/push/devices/${id}`, { method: 'DELETE' }),
  testDevice: (id: string) => call<void>(`/api/push/devices/${id}/test`, { method: 'POST' }),
}
