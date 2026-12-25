import type { FeedState } from '../lib/types'

const SILENCE_MS = 15000
const MAX_WAIT_MS = 30000

export interface UpstreamHooks {
  /** A function is asked before every attempt, for an exchange with more than one address. */
  url: string | (() => string)
  /** Fresh connection: subscribe to everything wanted. */
  onOpen(again: boolean): void
  onMessage(msg: Record<string, unknown>): void
  /** `again` is false until the first connection has been up. */
  onState(state: FeedState, again: boolean): void
}

/** One socket to an exchange that keeps itself alive while `want(true)`. */
export class Upstream {
  private ws: WebSocket | null = null
  private wanted = false
  private attempt = 0
  private retry: ReturnType<typeof setTimeout> | undefined
  private watch: ReturnType<typeof setInterval> | undefined
  private heard = 0
  private since = 0
  private opened = false
  private readonly hooks: UpstreamHooks

  constructor(hooks: UpstreamHooks) {
    this.hooks = hooks
    if (typeof window === 'undefined') return
    window.addEventListener('online', () => this.nudge())
    document.addEventListener('visibilitychange', () => !document.hidden && this.nudge())
  }

  get live(): boolean {
    return this.ws?.readyState === 1
  }

  want(on: boolean): void {
    if (on === this.wanted) return
    this.wanted = on
    if (on) {
      this.attempt = 0
      this.connect()
    } else {
      clearTimeout(this.retry)
      this.drop()
      this.opened = false
      this.hooks.onState('idle', false)
    }
  }

  send(data: object): void {
    if (this.live) this.ws!.send(JSON.stringify(data))
  }

  /** A phone can freeze a page for hours; the socket then still claims to be open. */
  private nudge(): void {
    if (!this.wanted) return
    if (this.ws && Date.now() - this.heard > SILENCE_MS) this.drop()
    if (!this.ws) {
      this.attempt = 0
      this.connect()
    }
  }

  private connect(): void {
    clearTimeout(this.retry)
    if (this.ws || !this.wanted) return
    this.hooks.onState('connecting', this.opened)
    const { url } = this.hooks
    const ws = new WebSocket(typeof url === 'function' ? url() : url)
    this.ws = ws
    this.heard = Date.now()
    this.watch = setInterval(() => Date.now() - this.heard > SILENCE_MS && this.lost(), 3000)
    ws.onopen = () => {
      this.heard = this.since = Date.now()
      this.hooks.onState('live', this.opened)
      this.hooks.onOpen(this.opened)
      this.opened = true
    }
    ws.onmessage = (event) => {
      this.heard = Date.now()
      let msg: unknown
      try {
        msg = JSON.parse(String(event.data))
      } catch {
        return
      }
      if (typeof msg === 'object' && msg !== null) this.hooks.onMessage(msg as Record<string, unknown>)
    }
    ws.onclose = () => this.lost()
  }

  private drop(): void {
    clearInterval(this.watch)
    const ws = this.ws
    if (!ws) return
    this.ws = null
    ws.onopen = ws.onmessage = ws.onclose = null
    ws.close()
  }

  private lost(): void {
    // Only a connection that lasted resets the backoff, or a server that accepts and drops would be hammered.
    if (this.since && Date.now() - this.since > SILENCE_MS) this.attempt = 0
    this.since = 0
    this.drop()
    if (!this.wanted) return
    const wait = Math.min(MAX_WAIT_MS, 1000 * 2 ** this.attempt++) * (0.5 + Math.random() * 0.5)
    this.hooks.onState(this.attempt > 2 ? 'down' : 'connecting', this.opened)
    this.retry = setTimeout(() => this.connect(), wait)
  }
}
