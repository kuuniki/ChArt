import { directFetch, DirectSocket } from './index'

// Written with a dot so that Vite replaces it and drops the unused half from each build.
/** True in the build for static hosting (`VITE_MODE_DIRECT=1`), where the page talks to the exchanges itself. */
export const DIRECT = import.meta.env.VITE_MODE_DIRECT === '1'

/** `fetch` for Wickline's own API. */
export const request: (path: string, init?: RequestInit) => Promise<Response> = DIRECT
  ? directFetch
  : (path, init) => fetch(path, init)

export function openSocket(): WebSocket {
  if (DIRECT) return new DirectSocket() as unknown as WebSocket
  return new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`)
}
