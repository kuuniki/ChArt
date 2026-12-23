import type { ISeriesApi, ISeriesPrimitive, ISeriesPrimitiveAxisView, SeriesAttachedParameter, Time } from 'lightweight-charts'
import type { Target } from '../draw/render'
import { cancelFrame, onFrame } from '../lib/frame'

export interface AlertLevel {
  id: string
  price: number
}

const REACH = 5
const FINGER = 22
const COLOR = '#e8b84a'
const INK = '#1b1820'
/** The tag with the bell, at the right end of the line. */
const TAG = { width: 22, height: 18, right: 6 }
const BELL = 'M8 1.6a4.2 4.2 0 0 0-4.2 4.2v2.9L2.5 11.2h11l-1.3-2.5V5.8A4.2 4.2 0 0 0 8 1.6zM6.3 12.4a1.7 1.7 0 0 0 3.4 0z'

interface Press {
  id: string
  x: number
  y: number
  at: number
  /** A finger only taps; a mouse can drag. */
  drags: boolean
  moved: boolean
  /** Where the line was. */
  from: number
}

/** The prices that alerts wait for. A mouse drags a line to another price; a click or tap opens it. */
export class AlertLines {
  onMove: (id: string, price: number) => void = () => {}
  onOpen: (id: string) => void = () => {}
  private readonly host: HTMLElement
  private readonly candles: ISeriesApi<'Candlestick', Time>
  /** The next press belongs to a drawing tool. */
  private readonly taken: () => boolean
  private readonly bell = new Path2D(BELL)
  private readonly primitive: ISeriesPrimitive<Time>
  private levels: AlertLevel[] = []
  private labels: ISeriesPrimitiveAxisView[] = []
  private press: Press | null = null
  private redraw = (): void => {}
  private readonly stop = new AbortController()

  constructor(host: HTMLElement, candles: ISeriesApi<'Candlestick', Time>, taken: () => boolean) {
    this.host = host
    this.candles = candles
    this.taken = taken
    const lines = [{ zOrder: () => 'top' as const, renderer: () => ({ draw: this.draw }) }]
    this.primitive = {
      attached: (p: SeriesAttachedParameter<Time>) => {
        this.redraw = p.requestUpdate
      },
      updateAllViews: () => {},
      paneViews: () => lines,
      priceAxisViews: () => this.labels,
      hitTest: (x, y) => {
        const id = this.press || this.taken() ? null : this.find(x, y, false)
        return id ? { cursorStyle: 'ns-resize', externalId: id, zOrder: 'top' } : null
      },
    }
    candles.attachPrimitive(this.primitive)
    const options = { capture: true, signal: this.stop.signal }
    host.addEventListener('pointerdown', this.onDown, options)
    host.addEventListener('mousedown', (e) => this.press?.drags && e.stopPropagation(), options)
    window.addEventListener('pointermove', this.onDrag, options)
    window.addEventListener('pointerup', this.onUp, options)
    window.addEventListener('pointercancel', this.onCancel, options)
    window.addEventListener(
      'keydown',
      (e) => {
        if (e.key !== 'Escape' || !this.press) return
        e.stopPropagation()
        this.onCancel()
      },
      options,
    )
  }

  set(levels: readonly AlertLevel[]): void {
    const held = this.press?.moved ? this.levels.find((l) => l.id === this.press!.id) : undefined
    this.levels = levels.map((l) => (l.id === held?.id ? held : { ...l }))
    this.labels = this.levels.map((l) => ({
      coordinate: () => this.y(l) ?? 0,
      text: () => this.candles.priceFormatter().format(l.price),
      textColor: () => INK,
      backColor: () => COLOR,
      visible: () => this.y(l) !== null,
      tickVisible: () => true,
    }))
    this.redraw()
  }

  destroy(): void {
    this.stop.abort()
    cancelFrame(this.paint)
    this.candles.detachPrimitive(this.primitive)
  }

  /** Null while the price is above or below what the chart shows. */
  private y(level: AlertLevel): number | null {
    const y = this.candles.priceToCoordinate(level.price)
    return y !== null && y >= 0 && y <= this.candles.getPane().getHeight() ? y : null
  }

  private readonly draw = (target: Target): void => {
    if (this.levels.length === 0) return
    target.useMediaCoordinateSpace(({ context: g, mediaSize }) => {
      for (const level of this.levels) {
        const at = this.y(level)
        if (at === null) continue
        const y = Math.round(at) + 0.5
        const left = mediaSize.width - TAG.right - TAG.width
        g.strokeStyle = COLOR
        g.lineWidth = 1
        g.setLineDash([6, 4])
        g.beginPath()
        g.moveTo(0, y)
        g.lineTo(left, y)
        g.stroke()
        g.setLineDash([])
        g.fillStyle = COLOR
        g.beginPath()
        g.roundRect(left, y - TAG.height / 2, TAG.width, TAG.height, 3)
        g.fill()
        g.save()
        g.translate(left + (TAG.width - 14) / 2, y - 7)
        g.scale(14 / 16, 14 / 16)
        g.fillStyle = INK
        g.fill(this.bell)
        g.restore()
      }
    })
  }

  private plot(): DOMRect {
    const row = this.candles.getPane().getHTMLElement()
    return (row?.children[1] ?? this.host).getBoundingClientRect()
  }

  /** A mouse can take the whole line, a finger only the tag, or panning would often hit one. */
  private find(x: number, y: number, finger: boolean): string | null {
    if (finger && x < this.plot().width - TAG.right - TAG.width / 2 - FINGER) return null
    let best: string | null = null
    let distance = finger ? FINGER : REACH + 0.5
    for (const level of this.levels) {
      const d = Math.abs((this.y(level) ?? Infinity) - y)
      if (d < distance) [best, distance] = [level.id, d]
    }
    return best
  }

  private readonly onDown = (e: PointerEvent): void => {
    this.press = null
    if (e.button !== 0 || !e.isPrimary || this.levels.length === 0 || this.taken() || !(e.target instanceof HTMLCanvasElement)) return
    const box = this.plot()
    const [x, y] = [e.clientX - box.left, e.clientY - box.top]
    if (x < 0 || x > box.width || y < 0 || y > box.height) return
    const finger = e.pointerType === 'touch'
    const id = this.find(x, y, finger)
    const level = this.levels.find((l) => l.id === id)
    if (!level) return
    this.press = { id: level.id, x: e.clientX, y: e.clientY, at: performance.now(), drags: !finger, moved: false, from: level.price }
    if (!finger) e.stopImmediatePropagation()
  }

  private readonly onDrag = (e: PointerEvent): void => {
    const p = this.press
    if (!p || !e.isPrimary) return
    // A press that shakes by a few pixels is not a move.
    if (!p.moved && Math.hypot(e.clientX - p.x, e.clientY - p.y) < (p.drags ? 3 : 10)) return
    if (!p.drags) {
      this.press = null
      return
    }
    p.moved = true
    p.y = e.clientY
    onFrame(this.paint)
  }

  private readonly paint = (): void => {
    const p = this.press
    if (p?.moved) this.put(p.id, this.under(p.y))
  }

  private put(id: string, price: number | null): void {
    const level = this.levels.find((l) => l.id === id)
    if (!level || price === null) return
    level.price = price
    this.redraw()
  }

  private under(clientY: number): number | null {
    const box = this.plot()
    const price = this.candles.coordinateToPrice(Math.max(0, Math.min(box.height, clientY - box.top)))
    if (price === null) return null
    const format = this.candles.options().priceFormat
    const step = ('minMove' in format && format.minMove) || 0.01
    return Number((Math.round(price / step) * step).toPrecision(12))
  }

  private readonly onUp = (): void => {
    const p = this.press
    if (!p) return
    if (p.moved) this.paint()
    this.press = null
    const level = this.levels.find((l) => l.id === p.id)
    if (p.moved) {
      if (level) this.onMove(level.id, level.price)
    } else if (performance.now() - p.at < 500) this.onOpen(p.id)
  }

  private readonly onCancel = (): void => {
    const p = this.press
    this.press = null
    if (p) this.put(p.id, p.from)
  }
}
