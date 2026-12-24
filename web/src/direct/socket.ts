import { DirectError } from './errors'
import type { Engine } from './engine'
import type { Shelf } from './scripts'
import type { StateStore } from './state'

const MAX_SERIES = 64
const MAX_QUOTES = 200

/** The part of `WebSocket` the app uses, answered inside the page. Speaks the `/ws` protocol. */
export abstract class LocalSocket extends EventTarget {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly CLOSED = 3
  readonly CONNECTING = 0
  readonly OPEN = 1
  readonly CLOSING = 2
  readonly CLOSED = 3
  readonly url: string
  readyState: number = LocalSocket.CONNECTING
  onopen: ((event: Event) => void) | null = null
  onmessage: ((event: MessageEvent) => void) | null = null
  onclose: ((event: Event) => void) | null = null
  onerror: ((event: Event) => void) | null = null
  private readonly engine: Engine
  private readonly series = new Set<string>()
  private detach: (() => void)[] = []

  constructor(engine: Engine, state: StateStore, scripts: Shelf, url: string | URL = 'direct:') {
    super()
    this.engine = engine
    this.url = String(url)
    setTimeout(() => {
      if (this.readyState !== LocalSocket.CONNECTING) return
      this.readyState = LocalSocket.OPEN
      this.detach = [
        engine.attach(this.deliver),
        state.onSaved((key, rev) => this.deliver({ type: 'state', key, rev })),
        scripts.onChange(() => this.deliver({ type: 'scripts' })),
      ]
      this.fire(new Event('open'))
    }, 0)
  }

  /** Never inside the caller's own `send`, as with a real socket. */
  private readonly deliver = (msg: object): void => {
    const data = JSON.stringify(msg)
    queueMicrotask(() => {
      if (this.readyState === LocalSocket.OPEN) this.fire(new MessageEvent('message', { data }))
    })
  }

  private fire(event: Event): void {
    if (event.type === 'open') this.onopen?.(event)
    else if (event.type === 'message') this.onmessage?.(event as MessageEvent)
    else if (event.type === 'close') this.onclose?.(event)
    this.dispatchEvent(event)
  }

  send(text: string): void {
    if (this.readyState === LocalSocket.CONNECTING) throw new DOMException('Still connecting.', 'InvalidStateError')
    if (this.readyState !== LocalSocket.OPEN) return
    try {
      this.handle(JSON.parse(text) as Record<string, unknown>)
    } catch (error) {
      const message = error instanceof DirectError ? error.message : 'That message could not be read.'
      this.deliver({ type: 'error', message })
    }
  }

  private handle(msg: Record<string, unknown>): void {
    const symbol = String(msg['symbol'] ?? '')
    const tf = String(msg['tf'] ?? '')
    switch (msg['op']) {
      case 'sub':
        if (!this.series.has(`${symbol}|${tf}`) && this.series.size >= MAX_SERIES)
          throw new DirectError(400, `At most ${MAX_SERIES} charts can be live at once.`)
        this.engine.subscribe(this.deliver, symbol, tf)
        this.series.add(`${symbol}|${tf}`)
        break
      case 'unsub':
        if (this.series.delete(`${symbol}|${tf}`)) this.engine.unsubscribe(this.deliver, symbol, tf)
        break
      case 'quotes': {
        const symbols = Array.isArray(msg['symbols']) ? msg['symbols'] : []
        this.engine.setQuotes(this.deliver, symbols.filter((s) => typeof s === 'string').slice(0, MAX_QUOTES))
        break
      }
      case 'ping':
        this.deliver({ type: 'pong' })
        break
      default:
        throw new DirectError(400, 'That message could not be read.')
    }
  }

  close(): void {
    if (this.readyState >= LocalSocket.CLOSING) return
    this.readyState = LocalSocket.CLOSING
    for (const fn of this.detach) fn()
    this.detach = []
    setTimeout(() => {
      this.readyState = LocalSocket.CLOSED
      this.fire(new Event('close'))
    }, 0)
  }
}
