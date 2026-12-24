import { DIRECT } from '../lib/direct'
import { directFetch, DirectSocket } from './index'

/** `fetch` for Wickit's own API. */
export const request: (path: string, init?: RequestInit) => Promise<Response> = DIRECT
  ? directFetch
  : (path, init) => fetch(path, init)

export function openSocket(): WebSocket {
  if (DIRECT) return new DirectSocket() as unknown as WebSocket
  return new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`)
}
