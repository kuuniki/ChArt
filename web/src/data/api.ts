import type { Timeframe } from '../lib/timeframe'
import type { CandlesResponse, ProviderInfo, Stored, SymbolInfo } from '../lib/types'

export class ApiError extends Error {
  readonly status: number
  readonly body: unknown
  constructor(status: number, message: string, body?: unknown) {
    super(message)
    this.status = status
    this.body = body
  }
}

const UNREACHABLE = 'Wickline did not answer. Check that Tailscale is connected on this device.'

async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  const timeout = AbortSignal.timeout(20000)
  const signal = init.signal ? AbortSignal.any([init.signal, timeout]) : timeout
  let res: Response
  try {
    res = await fetch(path, { ...init, signal, headers: { Accept: 'application/json', ...init.headers } })
  } catch (error) {
    if (init.signal?.aborted) throw error
    throw new ApiError(0, UNREACHABLE)
  }
  const body: unknown = await res.json().catch(() => null)
  if (res.ok) {
    if (body === null) throw new ApiError(res.status, 'Wickline sent an answer this app cannot read. Reload the page.')
    return body as T
  }
  const said = (body as { error?: unknown } | null)?.error
  throw new ApiError(res.status, typeof said === 'string' ? said : `The server answered with error ${res.status}.`, body)
}

export const api = {
  me: () => call<{ login: string; name: string }>('/api/me'),
  providers: () => call<ProviderInfo[]>('/api/providers'),
  symbols: (q: string, limit = 50, signal?: AbortSignal) =>
    call<SymbolInfo[]>(`/api/symbols?${new URLSearchParams({ q, limit: String(limit) })}`, signal ? { signal } : {}),
  candles: (symbol: string, tf: Timeframe, before: number | null, limit: number, signal?: AbortSignal) => {
    const query = new URLSearchParams({ symbol, tf, limit: String(limit) })
    if (before !== null) query.set('before', String(before))
    return call<CandlesResponse>(`/api/candles?${query}`, signal ? { signal } : {})
  },
  getState: (key: string) => call<Stored>(`/api/state/${key}`),
  putState: (key: string, rev: number, value: unknown, keepalive = false) =>
    call<{ rev: number }>(`/api/state/${key}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ rev, value }),
      keepalive,
    }),
}
