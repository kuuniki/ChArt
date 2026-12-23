import { signal } from '@preact/signals'
import type { Firing } from '../alerts/types'
import type { Timeframe } from '../lib/timeframe'

export type ServerMessage =
  | { type: 'bar'; symbol: string; tf: string; bar: unknown; closed: boolean; partial?: boolean }
  | { type: 'quote'; symbol: string; last: number; open24h: number | null }
  | { type: 'status'; provider: string; state: string; message?: string }
  | { type: 'notice'; symbol: string; message?: string }
  | { type: 'resync'; symbol: string; tf: string }
  | { type: 'state'; key: string; rev: number }
  | { type: 'error'; message: string }
  | { type: 'alerts' }
  | { type: 'scripts' }
  | { type: 'fired'; firing: Firing }
  | { type: 'pong' }

type Handler = (msg: ServerMessage) => void

const PING_MS = 20000
const SILENCE_MS = 45000
const HIDDEN_GRACE_MS = 60000
/** The server closes with this when the browser was signed out. */
const SIGNED_OUT = 4401

class Socket {
  /** Shown only once a connection has been missing long enough to matter. */
  readonly offline = signal(false)
  private ws: WebSocket | null = null
  private readonly subs = new Map<string, { symbol: string; tf: Timeframe }>()
  private quotes: string[] = []
  private readonly handlers = new Set<Handler>()
  private readonly openHandlers = new Set<() => void>()
  private refused: (told: boolean) => void = () => {}
  private attempt = 0
  private retry = 0
  private ping = 0
  private hide = 0
  private offlineTimer = 0
  private heard = 0
  private paused = false
  private stopped = false

  start(): void {
    this.connect()
    document.addEventListener('visibilitychange', () => {
      window.clearTimeout(this.hide)
      if (document.hidden) {
        this.hide = window.setTimeout(() => this.pause(), HIDDEN_GRACE_MS)
      } else this.wake()
    })
    window.addEventListener('online', () => this.wake())
    window.addEventListener('pageshow', (e) => e.persisted && this.wake())
  }

  onMessage(fn: Handler): void {
    this.handlers.add(fn)
  }

  /**
   * Runs when the server may no longer know this browser: `told` when it said so, otherwise it is only
   * a guess, because browsers do not say why a connection was refused.
   */
  onRefused(fn: (told: boolean) => void): void {
    this.refused = fn
  }

  /** Runs on every successful connection, the first one included. */
  onOpen(fn: () => void): void {
    this.openHandlers.add(fn)
  }

  subscribe(symbol: string, tf: Timeframe): void {
    this.subs.set(`${symbol}|${tf}`, { symbol, tf })
    this.send({ op: 'sub', symbol, tf })
  }

  unsubscribe(symbol: string, tf: Timeframe): void {
    if (this.subs.delete(`${symbol}|${tf}`)) this.send({ op: 'unsub', symbol, tf })
  }

  setQuotes(symbols: string[]): void {
    this.quotes = symbols.slice(0, 200)
    this.send({ op: 'quotes', symbols: this.quotes })
  }

  /** For good: whoever signs in next starts with a new page. */
  stop(): void {
    this.stopped = true
    window.clearTimeout(this.hide)
    window.clearTimeout(this.offlineTimer)
    this.offline.value = false
    this.pause()
  }

  private wake(): void {
    if (this.stopped) return
    this.paused = false
    // A phone can freeze the page for hours with the socket still claiming to be open.
    if (this.ws && Date.now() - this.heard > SILENCE_MS) this.drop()
    if (!this.ws) {
      this.attempt = 0
      this.connect()
    }
  }

  private pause(): void {
    this.paused = true
    window.clearTimeout(this.retry)
    this.drop()
  }

  private send(data: object): void {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(data))
  }

  private drop(): void {
    const ws = this.ws
    if (!ws) return
    this.ws = null
    window.clearInterval(this.ping)
    ws.onopen = ws.onmessage = ws.onclose = null
    ws.close()
  }

  private connect(): void {
    window.clearTimeout(this.retry)
    if (this.ws || this.paused) return
    const url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`
    const ws = new WebSocket(url)
    this.ws = ws
    this.heard = Date.now()
    if (!this.offlineTimer && !this.offline.value) {
      this.offlineTimer = window.setTimeout(() => {
        this.offline.value = true
      }, 3000)
    }
    ws.onopen = () => {
      this.attempt = 0
      this.heard = Date.now()
      window.clearTimeout(this.offlineTimer)
      this.offlineTimer = 0
      this.offline.value = false
      for (const s of this.subs.values()) this.send({ op: 'sub', ...s })
      if (this.quotes.length) this.send({ op: 'quotes', symbols: this.quotes })
      this.ping = window.setInterval(() => {
        if (Date.now() - this.heard > SILENCE_MS) this.lost()
        else this.send({ op: 'ping' })
      }, PING_MS)
      for (const fn of this.openHandlers) fn()
    }
    ws.onmessage = (event) => {
      this.heard = Date.now()
      let msg: ServerMessage
      try {
        msg = JSON.parse(String(event.data)) as ServerMessage
      } catch {
        return
      }
      for (const fn of this.handlers) fn(msg)
    }
    ws.onclose = (event) => {
      if (event.code === SIGNED_OUT) this.refused(true)
      else this.lost()
    }
  }

  private lost(): void {
    this.drop()
    if (this.paused) return
    if (!this.offlineTimer && !this.offline.value) {
      this.offlineTimer = window.setTimeout(() => {
        this.offline.value = true
      }, 3000)
    }
    if (this.attempt === 1) this.refused(false)
    const wait = Math.min(15000, 500 * 2 ** this.attempt++)
    this.retry = window.setTimeout(() => this.connect(), wait * (0.6 + Math.random() * 0.8))
  }
}

export const socket = new Socket()
