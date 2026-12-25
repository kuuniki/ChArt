import { batch, computed, signal, type Signal } from '@preact/signals'
import { newId } from '../lib/workspace'
import {
  PriceScaleMode,
  type IChartApiBase,
  type IPrimitivePaneView,
  type ISeriesApi,
  type ISeriesPrimitive,
  type ISeriesPrimitiveAxisView,
  type Logical,
  type SeriesAttachedParameter,
  type SeriesType,
  type Time,
  type UTCTimestamp,
} from 'lightweight-charts'
import { posToTime, shiftTime } from './axis'
import { simplify } from './geometry'
import { forgetWidths, FONT, paint, textWidth, type Target } from './render'
import { handlesOf, pick, pixels, place, posOf, Positions, type Camera, type Hit, type Placed } from './scene'
import { MAX_BRUSH_POINTS } from './schema'
import type { DrawingStore } from './store'
import { ASH, FIRST_COLOR, GROUND, label, LINEN, manyColors, TOOLS, UP, DOWN, type Shape } from './tools'
import type { BarLike, Drawing, Kind, Point, Px, Style } from './types'

export interface DrawingLayerOptions {
  chart: IChartApiBase<Time>
  /** The price series the drawings belong to. */
  series: ISeriesApi<SeriesType, Time>
  /** The element the chart was created in. */
  host: HTMLElement
  /** The bars on the chart, ascending. Read on every paint, so return the live array, not a copy. */
  bars: () => readonly BarLike[]
  /** Length of one bar in seconds. */
  tfSeconds: () => number
  /** Text for the time axis, in the chart's time zone. */
  formatTime: (time: number) => string
  /** See `Camera.align`. */
  align: (time: number) => number
  /** Tells the person something; with `undo`, offers to take it back. */
  say: (text: string, undo?: () => void) => void
  /** Shared by all charts: a picked tool draws on whichever chart is pressed next. */
  tool: Signal<Kind | null>
  magnet: Signal<boolean>
}

const REACH = { mouse: 6, touch: 22 }
const HANDLE_REACH = { mouse: 9, touch: 22 }
const MAGNET_REACH = { mouse: 28, touch: 36 }
/** How far above the finger the aiming point sits. */
const LIFT = 64
const HANDLE_LIFT = 48
const TAP_MS = 350
const TAP_PX = 8
const HOLD_MS = 140

const DEFAULT_STYLE: Style = { color: FIRST_COLOR, width: 2, line: 'solid' }

/** Kinds with many lines, which start out thin. */
const FINE: ReadonlySet<Kind> = new Set(['fib', 'fibext', 'measure'])

/** Alt and a letter picks a tool. */
export const KEYS: Readonly<Record<string, Kind>> = { t: 'trend', h: 'hline', v: 'vline', r: 'rect', f: 'fib', l: 'long', s: 'short', m: 'measure' }

type Pointer = 'mouse' | 'touch'
interface Spot extends Px {
  time: number
}
type Gesture =
  /** The chart may be panning. Only becomes a selection when the pointer lifts without moving. */
  | { type: 'watch'; start: Spot; pointer: Pointer; moved: boolean }
  /** `handle` is -1 when the whole drawing moves. */
  | { type: 'drag'; start: Spot; pointer: Pointer; moved: boolean; origin: Drawing; handle: number; from: Px }
  | { type: 'place'; start: Spot; pointer: Pointer; moved: boolean; aiming: boolean; trail: Spot[] }
  | { type: 'brush'; pointer: Pointer; path: Px[]; points: Point[] }

/**
 * Draws and edits a `DrawingStore` on one chart. Attach with `new DrawingLayer(options)`, give it a
 * store with `setStore`, and call `destroy` before the chart is removed.
 */
export class DrawingLayer {
  /** The tool being placed, or null when the pointer pans and selects. */
  readonly tool: Signal<Kind | null>
  readonly selectedId = signal<string | null>(null)
  readonly magnet: Signal<boolean>
  /** Points placed so far with the active tool. */
  readonly placed = signal(0)
  /** Id of a text drawing that was just placed, so the strip can open its text field. */
  readonly writing = signal<string | null>(null)
  readonly store = signal<DrawingStore | null>(null)
  /** Goes up on every change of the store, for the UI. */
  readonly revision = signal(0)
  readonly selected = computed<Drawing | null>(() => {
    void this.revision.value
    const id = this.selectedId.value
    return (id && this.store.value?.get(id)) || null
  })

  private readonly o: DrawingLayerOptions
  private readonly primitive: ISeriesPrimitive<Time>
  private requestUpdate: () => void = () => {}
  private stopStore: () => void = () => {}
  private readonly undoListeners: (() => void)[] = []
  private style: Style = DEFAULT_STYLE

  private readonly positions = new Positions()
  private version = 0
  private frameKey = ''
  private frame: { placed: Placed[]; top: Shape[]; handles: Px[] } = { placed: [], top: [], handles: [] }
  private priceViews: readonly ISeriesPrimitiveAxisView[] = []
  private timeViews: readonly ISeriesPrimitiveAxisView[] = []

  private gesture: Gesture | null = null
  private draft: Point[] = []
  /** Where the next point would go. */
  private aim: Point | null = null
  private lastPointer: Pointer = 'mouse'
  /** True while this layer, not the chart, handles the current mouse or touch sequence. */
  private owns = false
  private readonly fingers = new Set<number>()

  constructor(options: DrawingLayerOptions) {
    this.o = options
    this.tool = options.tool
    this.magnet = options.magnet
    const view = (zOrder: 'normal' | 'top', draw: (target: Target) => void): IPrimitivePaneView => ({
      zOrder: () => zOrder,
      renderer: () => ({ draw }),
    })
    const views = [view('normal', this.drawPlaced), view('top', this.drawTop)]
    this.primitive = {
      attached: (p: SeriesAttachedParameter<Time>) => void (this.requestUpdate = p.requestUpdate),
      detached: () => void (this.requestUpdate = () => {}),
      updateAllViews: () => this.refresh(),
      paneViews: () => views,
      priceAxisViews: () => this.priceViews,
      timeAxisViews: () => this.timeViews,
      hitTest: (x, y) => this.hover({ x, y }),
    }
    options.series.attachPrimitive(this.primitive)
    this.listen()
    this.undoListeners.push(
      this.tool.subscribe(() => this.dropDraft()),
      this.selectedId.subscribe(() => this.invalidate()),
    )
    if (typeof document !== 'undefined' && document.fonts)
      void document.fonts.load(`12px ${FONT}`).then(() => {
        forgetWidths()
        this.invalidate()
      }, () => {})
  }

  setStore(store: DrawingStore | null): void {
    if (store === this.store.peek()) return
    this.cancelGesture()
    this.stopStore()
    batch(() => {
      // The first store arrives while the chart opens, maybe next to one that is being drawn on.
      if (this.store.peek()) this.tool.value = null
      this.store.value = store
      this.selectedId.value = null
      this.writing.value = null
      this.revision.value++
    })
    this.dropDraft()
    this.stopStore =
      store?.subscribe(({ reason }) => {
        if (reason === 'load' || reason === 'undo' || reason === 'redo') this.gesture = this.gesture?.type === 'drag' ? null : this.gesture
        batch(() => {
          this.revision.value++
          const id = this.selectedId.peek()
          if (id && !store.get(id)) this.selectedId.value = null
        })
        this.invalidate()
      }) ?? (() => {})
    this.invalidate()
  }

  destroy(): void {
    this.cancelGesture()
    this.stopStore()
    for (const fn of this.undoListeners) fn()
    this.o.series.detachPrimitive(this.primitive)
  }

  /** Call after `bars` was replaced without the chart repainting. New bars on the chart are noticed by themselves. */
  invalidate(): void {
    this.version++
    this.requestUpdate()
  }

  // Commands for buttons and keys.

  pickTool(kind: Kind | null): void {
    batch(() => {
      this.tool.value = this.tool.peek() === kind ? null : kind
      if (this.tool.peek()) this.selectedId.value = null
    })
  }

  select(id: string | null): void {
    batch(() => {
      this.tool.value = null
      this.selectedId.value = id
    })
  }

  /** Selects a drawing and scrolls sideways to it when it is out of view. */
  reveal(id: string): void {
    this.select(id)
    const d = this.selected.peek()
    const cam = this.look()
    if (!d || !cam || d.kind === 'hline') return
    const pos = d.points.map((p) => posOf(cam, p.time))
    const x = cam.x0 + ((Math.min(...pos) + Math.max(...pos)) / 2) * cam.spacing
    if (x > 0 && x < cam.w) return
    const scale = this.o.chart.timeScale()
    const range = scale.getVisibleLogicalRange()
    const by = (x - cam.w / 2) / cam.spacing
    if (range) scale.setVisibleLogicalRange({ from: range.from + by, to: range.to + by })
  }

  undo(): void {
    if (this.draft.length > 0) {
      this.draft.pop()
      this.placed.value = this.draft.length
      this.invalidate()
    } else this.store.peek()?.undo()
  }

  redo(): void {
    this.store.peek()?.redo()
  }

  remove(): void {
    const d = this.selected.peek()
    const store = this.store.peek()
    if (!d || d.locked || !store) return
    store.remove(d.id)
    this.o.say(`Deleted ${TOOLS[d.kind].name.toLowerCase()}`, () => store.putBack([d]))
  }

  removeAll(): void {
    const store = this.store.peek()
    if (!store) return
    const gone = store.drawings
    store.clear()
    this.o.say(`Deleted ${gone.length} ${gone.length === 1 ? 'drawing' : 'drawings'}`, () => store.putBack(gone))
  }

  /** Changes the look of the selected drawing, and of the next ones. */
  restyle(patch: Partial<Style>): void {
    const d = this.selected.peek()
    if (d?.locked) return
    this.style = { ...this.style, ...patch }
    if (d) this.store.peek()?.update(d.id, { style: { ...d.style, ...patch } }, 'style')
  }

  setText(text: string): void {
    const d = this.selected.peek()
    if (d && !d.locked) this.report(this.store.peek()?.update(d.id, { text }, 'text'))
  }

  toggleLock(id = this.selectedId.peek()): void {
    const d = id && this.store.peek()?.get(id)
    if (d) this.store.peek()!.update(d.id, { locked: !d.locked })
  }

  toggleHidden(id = this.selectedId.peek()): void {
    const d = id && this.store.peek()?.get(id)
    if (!d) return
    this.store.peek()!.update(d.id, { hidden: !d.hidden })
    if (!d.hidden && this.selectedId.peek() === d.id) this.selectedId.value = null
  }

  /** A horizontal line at a price, without the tool. */
  addLevel(price: number): void {
    const bars = this.o.bars()
    const last = bars[bars.length - 1]
    if (!last) return
    const d = this.make('hline', [{ time: last[0], price }])
    if (this.report(this.store.peek()?.add(d))) this.select(d.id)
  }

  duplicate(): void {
    const d = this.selected.peek()
    const store = this.store.peek()
    const cam = this.look()
    if (!d || !store || !cam) return
    const at: Px = { x: cam.w / 2, y: cam.h / 2 }
    const moved = this.moved(d, at, { x: at.x + Math.max(24, cam.spacing), y: at.y + 24 }, cam)
    const copy: Drawing = { ...d, points: moved, id: newId(), locked: false, hidden: false }
    if (this.report(store.add(copy))) this.selectedId.value = copy.id
  }

  /** Handles the usual shortcuts. True when the key was used, so the caller can stop there. */
  key(e: KeyboardEvent): boolean {
    const t = e.target as Partial<HTMLElement> | null
    if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName ?? ''))) return false
    const cmd = e.ctrlKey || e.metaKey
    const name = e.key.toLowerCase()
    if (name === 'escape') {
      // The browser is about to close an open panel; the selection behind it stays.
      if (document.querySelector('.draw-pop:popover-open')) return false
      if (this.gesture?.type === 'drag' || this.gesture?.type === 'brush') this.cancelGesture()
      else if (this.draft.length > 0) this.dropDraft()
      else if (this.tool.peek()) this.tool.value = null
      else if (this.selectedId.peek()) this.selectedId.value = null
      else return false
    } else if (cmd && name === 'z') e.shiftKey ? this.redo() : this.undo()
    else if (cmd && name === 'y') this.redo()
    else if (cmd && name === 'd' && this.selected.peek()) this.duplicate()
    else if ((name === 'delete' || name === 'backspace') && !cmd && this.selected.peek()) this.remove()
    else if (e.altKey && !cmd && KEYS[e.code.replace('Key', '').toLowerCase()] && this.store.peek())
      this.pickTool(KEYS[e.code.replace('Key', '').toLowerCase()]!)
    else return false
    return true
  }

  /** For tests: the pixel of a point on this chart, or null when the chart is empty. */
  toPixel(p: Point): Px | null {
    const cam = this.look()
    return cam && { x: cam.x0 + posOf(cam, p.time) * cam.spacing, y: cam.y(p.price) }
  }

  /** For tests: how many drawings the last paint contained. */
  get onScreen(): number {
    return this.frame.placed.length
  }

  // Projection and painting.

  private look(): Camera | null {
    const { chart, series } = this.o
    const bars = this.o.bars()
    const tf = this.o.tfSeconds()
    const scale = chart.timeScale()
    const n = bars.length
    if (n === 0) return null
    // Whole numbers only: the library answers 0 for a fraction.
    const a = scale.logicalToCoordinate(0 as Logical)
    const b = scale.logicalToCoordinate(1 as Logical)
    if (a === null || b === null || b <= a) return null
    // The newest bars may not have reached the chart yet, so look for one that has.
    let first = 0
    for (const i of [0, n - 1, n - 2, n >> 1]) {
      const at = i < 0 ? null : scale.timeToIndex(bars[i]![0] as UTCTimestamp, false)
      if (at !== null) {
        first = at - i
        break
      }
    }
    const { w, h } = this.paneSize()
    return {
      w,
      h,
      x0: a + first * (b - a),
      spacing: b - a,
      tf,
      bars,
      align: this.o.align,
      barsKey: `${n}|${bars[0]![0]}|${bars[n - 1]![0]}|${tf}`,
      y: (price) => series.priceToCoordinate(price) ?? NaN,
      price: (value) => series.priceFormatter().format(value),
      textWidth,
    }
  }

  private paneSize(): { w: number; h: number } {
    const pane = this.o.series.getPane()
    return { w: this.o.chart.timeScale().width(), h: pane.getHeight() }
  }

  /** Runs before each paint and does nothing unless the view, the bars or the drawings changed. */
  private refresh(): void {
    const cam = this.look()
    const { series } = this.o
    const key = cam
      ? [
          this.version,
          cam.barsKey,
          cam.x0,
          cam.spacing,
          cam.w,
          cam.h,
          series.coordinateToPrice(0),
          series.coordinateToPrice(cam.h),
          series.priceScale().options().mode,
        ].join('|')
      : ''
    if (key === this.frameKey) return
    this.frameKey = key
    const selected = this.selected.peek()
    const placed: Placed[] = []
    if (cam)
      for (const d of this.store.peek()?.drawings ?? []) {
        const p = d.hidden ? null : place(d, this.positions, cam)
        if (p) placed.push(p)
      }
    const active = cam && selected && placed.some((p) => p.drawing.id === selected.id) ? selected : null
    this.frame = { placed, top: cam ? this.topShapes(cam) : [], handles: active ? handlesOf(active, this.positions, cam!) : [] }
    this.labelAxes(cam, placed, active)
  }

  private readonly drawPlaced = (target: Target): void => {
    this.refresh()
    const { placed } = this.frame
    if (placed.length === 0) return
    target.useMediaCoordinateSpace(({ context }) => {
      for (const p of placed) paint(context, p.shapes, devicePixelRatio)
    })
  }

  private readonly drawTop = (target: Target): void => {
    this.refresh()
    const { top, handles, placed } = this.frame
    const d = this.selected.peek()
    const free = d && (d.kind === 'text' || d.kind === 'brush') ? placed.find((p) => p.drawing.id === d.id) : null
    if (top.length === 0 && handles.length === 0 && !free) return
    target.useMediaCoordinateSpace(({ context: g }) => {
      paint(g, top, devicePixelRatio)
      g.strokeStyle = d?.locked ? '#a89fb1' : '#e8b84a'
      if (free) {
        const { x0, y0, x1, y1 } = free.box
        g.lineWidth = 1
        g.setLineDash([3, 3])
        g.strokeRect(x0 - 4, y0 - 4, x1 - x0 + 8, y1 - y0 + 8)
        g.setLineDash([])
      }
      g.lineWidth = 2
      g.fillStyle = GROUND
      const r = this.lastPointer === 'touch' ? 7 : 5
      for (const p of handles) {
        g.beginPath()
        g.arc(p.x, p.y, r, 0, Math.PI * 2)
        g.fill()
        g.stroke()
      }
    })
  }

  /** The drawing being placed and, on touch, the aiming cross. */
  private topShapes(cam: Camera): Shape[] {
    const kind = this.tool.peek()
    const out: Shape[] = []
    if (kind && (this.draft.length > 0 || this.gesture?.type === 'brush')) {
      const points =
        this.gesture?.type === 'brush' ? this.gesture.points : this.aim ? [...this.draft, this.aim] : this.draft
      const d = this.make(kind, points)
      if (points.length >= 2) {
        const snap = kind !== 'brush'
        const pos = points.map((p) => posOf(cam, p.time, snap))
        const px = pixels(d, pos, cam)
        out.push(...TOOLS[kind].shapes(d, px, { ...cam, bars: pos }))
      }
      if (kind !== 'brush')
        for (const p of this.draft) out.push(dot(this.pixel(p, cam), LINEN))
    }
    const g = this.gesture
    const aiming = g?.type === 'place' && g.aiming
    const lifted = g?.type === 'drag' && g.pointer === 'touch' && g.handle >= 0 && g.moved
    if (this.aim && (aiming || lifted)) {
      const p = this.pixel(this.aim, cam)
      const cross = (a: Px, b: Px): Shape => ({ t: 'line', pts: [a, b], color: LINEN, width: 1, look: 'dotted', alpha: 0.8 })
      out.push(
        cross({ x: 0, y: p.y }, { x: cam.w, y: p.y }),
        cross({ x: p.x, y: 0 }, { x: p.x, y: cam.h }),
        ...ring(p),
        label(cam, {
          x: p.x > cam.w / 2 ? p.x - 14 : p.x + 14,
          y: p.y < 50 ? p.y + 14 : p.y - 14,
          h: p.x > cam.w / 2 ? 'right' : 'left',
          v: p.y < 50 ? 'top' : 'bottom',
          lines: [cam.price(this.aim.price)],
          size: 13,
          color: GROUND,
          back: LINEN,
        }),
      )
    } else if (kind && this.aim && this.magnet.peek() && kind !== 'brush') out.push(dot(this.pixel(this.aim, cam), LINEN))
    return out
  }

  private pixel(p: Point, cam: Camera): Px {
    return { x: cam.x0 + posOf(cam, p.time) * cam.spacing, y: cam.y(p.price) }
  }

  private labelAxes(cam: Camera | null, placed: readonly Placed[], active: Drawing | null): void {
    const prices: ISeriesPrimitiveAxisView[] = []
    const times: ISeriesPrimitiveAxisView[] = []
    const price = (value: number, back: string) => {
      const y = cam!.y(value)
      const text = cam!.price(value)
      prices.push({ coordinate: () => y, text: () => text, textColor: () => GROUND, backColor: () => back })
    }
    const time = (d: Drawing, i: number, back: string) => {
      const x = cam!.x0 + this.positions.of(d, cam!)[i]! * cam!.spacing
      const text = this.o.formatTime(d.points[i]!.time)
      if (text) times.push({ coordinate: () => x, text: () => text, textColor: () => GROUND, backColor: () => back })
    }
    if (cam) {
      for (const { drawing: d } of placed) {
        if (d === active) continue
        if (d.kind === 'hline' || d.kind === 'hray') price(d.points[0]!.price, d.style.color)
        if (d.kind === 'vline') time(d, 0, d.style.color)
      }
      if (active && active.kind !== 'brush') {
        // A tool with a colour for every level has none of its own.
        const own = manyColors(active) ? ASH : active.style.color
        const tone = (i: number) => (active.kind === 'long' || active.kind === 'short') && i > 0 ? (i === 1 ? UP : DOWN) : own
        active.points.forEach((p, i) => {
          if (active.kind !== 'vline') price(p.price, tone(i))
          if (active.kind !== 'hline' && !(i === 2 && (active.kind === 'long' || active.kind === 'short'))) time(active, i, own)
        })
      }
    }
    if (prices.length > 0 || this.priceViews.length > 0) this.priceViews = prices
    if (times.length > 0 || this.timeViews.length > 0) this.timeViews = times
  }

  // Pointer input.

  private listen(): void {
    const { host } = this.o
    const on = <K extends keyof HTMLElementEventMap>(el: HTMLElement | Window, type: K, fn: (e: HTMLElementEventMap[K]) => void) => {
      const options = { capture: true, passive: false }
      el.addEventListener(type, fn as EventListener, options)
      this.undoListeners.push(() => el.removeEventListener(type, fn as EventListener, options))
    }
    on(host, 'pointerdown', this.onDown)
    on(host, 'pointermove', this.onHover)
    on(host, 'pointerleave', this.onLeave)
    // On window, so a drag that leaves the chart still ends.
    on(window, 'pointermove', this.onMove)
    on(window, 'pointerup', this.onUp)
    on(window, 'pointercancel', this.onCancel)
    // The chart listens to mouse and touch events, which follow the pointer events. Swallowing them
    // here stops a pan without touching the chart's own scroll options.
    for (const type of ['mousedown', 'touchstart', 'touchmove', 'touchend', 'touchcancel'] as const)
      on(host, type, (e) => {
        if (!this.owns) return
        e.stopPropagation()
        if (type !== 'mousedown' && e.cancelable) e.preventDefault()
      })
  }

  private rect(): DOMRect {
    // The middle cell of the pane's row is the plot; its neighbours are the price scales.
    const row = this.o.series.getPane().getHTMLElement()
    return (row?.children[1] ?? this.o.host).getBoundingClientRect()
  }

  private spot(e: PointerEvent): Spot {
    const r = this.rect()
    return { x: e.clientX - r.left, y: e.clientY - r.top, time: performance.now() }
  }

  private readonly onDown = (e: PointerEvent): void => {
    if (e.pointerType === 'touch') {
      this.fingers.add(e.pointerId)
      if (this.fingers.size > 1) {
        // A second finger means zoom: hand the gesture to the chart until every finger is up.
        this.cancelGesture()
        this.owns = false
        return
      }
    } else if (e.button !== 0) return
    this.owns = false
    this.lastPointer = e.pointerType === 'mouse' ? 'mouse' : 'touch'
    const pointer = this.lastPointer
    const at = this.spot(e)
    const cam = this.look()
    if (!cam || !this.store.peek() || !(e.target instanceof HTMLCanvasElement)) return
    if (at.x < 0 || at.y < 0 || at.x > cam.w || at.y > cam.h) return

    const kind = this.tool.peek()
    if (kind) {
      this.owns = true
      // A cross left over from an earlier tap would look like a second aiming point.
      if (pointer === 'touch') this.o.chart.clearCrosshairPosition()
      if (kind === 'brush') {
        this.gesture = { type: 'brush', pointer, path: [], points: [] }
        this.stroke(at, cam)
      } else {
        this.gesture = { type: 'place', start: at, pointer, moved: false, aiming: false, trail: [at] }
        if (pointer === 'mouse') {
          this.aim = this.snap(at, cam, pointer, e)
          this.commitPoint()
        } else
          setTimeout(() => {
            if (this.gesture?.type === 'place' && this.gesture.start === at) this.aimAt(at, e)
          }, HOLD_MS)
      }
      return
    }

    const selected = this.selected.peek()
    this.refresh()
    if (selected && !selected.locked) {
      const handle = nearest(this.frame.handles, at, HANDLE_REACH[pointer])
      if (handle >= 0) return this.startDrag(at, pointer, selected, handle, this.frame.handles[handle]!)
      const own = this.frame.placed.filter((p) => p.drawing.id === selected.id)
      if (pick(own, at, REACH[pointer])) return this.startDrag(at, pointer, selected, -1, at)
    }
    const hit = pick(this.frame.placed, at, REACH[pointer])
    // With a mouse a line can be grabbed at once. A finger pans unless the drawing is selected first.
    if (hit?.edge && pointer === 'mouse' && !hit.drawing.locked) {
      this.selectedId.value = hit.drawing.id
      return this.startDrag(at, pointer, hit.drawing, -1, at)
    }
    this.gesture = { type: 'watch', start: at, pointer, moved: false }
  }

  private startDrag(start: Spot, pointer: Pointer, origin: Drawing, handle: number, from: Px): void {
    this.owns = true
    this.gesture = { type: 'drag', start, pointer, moved: false, origin, handle, from }
  }

  private readonly onHover = (e: PointerEvent): void => {
    if (e.pointerType !== 'mouse' || this.gesture || !this.tool.peek()) return
    const cam = this.look()
    if (!cam) return
    this.aim = this.snap(this.spot(e), cam, 'mouse', e)
    if (this.draft.length > 0 || this.magnet.peek()) this.invalidate()
  }

  private readonly onLeave = (e: PointerEvent): void => {
    if (e.target !== this.o.host || this.gesture || !this.aim) return
    this.aim = null
    this.invalidate()
  }

  private readonly onMove = (e: PointerEvent): void => {
    const g = this.gesture
    if (!g || (e.pointerType === 'touch' && !this.fingers.has(e.pointerId))) return
    const cam = this.look()
    if (!cam) return
    const at = this.spot(e)
    if (g.type === 'brush') return this.stroke(at, cam)
    const far = Math.hypot(at.x - g.start.x, at.y - g.start.y)
    if (far > (g.pointer === 'touch' ? TAP_PX : 3)) g.moved = true
    if (g.type === 'place') {
      g.trail.push(at)
      if (g.pointer === 'touch') {
        if (g.moved || g.aiming) this.aimAt(at, e)
      } else {
        this.aim = this.snap(at, cam, 'mouse', e)
        this.invalidate()
      }
    } else if (g.type === 'drag' && g.moved) {
      let points: Point[]
      if (g.handle >= 0) {
        // On touch the handle rises out from under the finger as the drag begins.
        const lift = g.pointer === 'touch' ? HANDLE_LIFT * Math.min(1, far / 40) : 0
        const to = { x: g.from.x + at.x - g.start.x, y: g.from.y + at.y - g.start.y - lift }
        this.aim = this.snap(to, cam, g.pointer, e)
        points = TOOLS[g.origin.kind].drag(g.origin.points, g.handle, this.aim)
      } else points = this.moved(g.origin, g.start, at, cam)
      if (points.every(valid)) this.store.peek()?.preview({ ...g.origin, points })
    }
  }

  private readonly onUp = (e: PointerEvent): void => {
    if (e.pointerType === 'touch' && !this.fingers.delete(e.pointerId)) return
    const g = this.gesture
    if (!g) return
    this.gesture = null
    const at = this.spot(e)
    if (g.type === 'brush') return this.finishStroke(g)
    const quick = !g.moved && at.time - g.start.time < TAP_MS
    if (g.type === 'drag') {
      this.aim = null
      this.store.peek()?.settle()
      this.invalidate()
      // A tap inside the selected drawing may be meant for another one on top of it.
      if (quick && g.handle < 0 && g.pointer === 'touch') this.tap(at, g.pointer)
    } else if (g.type === 'place') {
      const cam = this.look()
      if (!cam) return
      if (g.pointer === 'mouse') {
        // Press, drag and release places two points in one go.
        if (g.moved && this.draft.length > 0) this.commitPoint()
      } else {
        if (g.aiming) this.aimAt(steady(g.trail, at), e)
        else this.aim = this.snap(at, cam, 'touch', e)
        this.commitPoint()
        this.aim = null
        this.invalidate()
      }
    } else if (quick) this.tap(at, g.pointer)
  }

  private readonly onCancel = (e: PointerEvent): void => {
    this.fingers.delete(e.pointerId)
    if (this.gesture) this.cancelGesture()
  }

  private tap(at: Px, pointer: Pointer): void {
    this.refresh()
    this.selectedId.value = pick(this.frame.placed, at, REACH[pointer])?.drawing.id ?? null
  }

  private hover(at: Px): { cursorStyle: string; externalId: string; zOrder: 'normal' } | null {
    if (this.lastPointer === 'touch' && this.fingers.size > 0) return null
    const answer = (cursorStyle: string, externalId: string) => ({ cursorStyle, externalId, zOrder: 'normal' as const })
    if (this.tool.peek()) return answer('crosshair', 'drawing-tool')
    const d = this.selected.peek()
    if (d && !d.locked && nearest(this.frame.handles, at, HANDLE_REACH.mouse) >= 0) return answer('grab', d.id)
    const hit: Hit | null = pick(this.frame.placed, at, REACH.mouse)
    if (!hit || (!hit.edge && hit.drawing.id !== d?.id)) return null
    return answer(hit.drawing.locked ? 'pointer' : 'move', hit.drawing.id)
  }

  /** The point under a pixel: always on a bar, and on its open, high, low or close when the magnet is near one. */
  private snap(at: Px, cam: Camera, pointer: Pointer, e: { ctrlKey: boolean; metaKey: boolean }): Point {
    const x = Math.max(0, Math.min(cam.w, at.x))
    const y = Math.max(0, Math.min(cam.h, at.y))
    const pos = Math.round((x - cam.x0) / cam.spacing)
    const time = Math.round(posToTime(cam.bars, cam.tf, pos))
    // Holding Ctrl or Cmd turns the magnet the other way for one point.
    if (this.magnet.peek() !== (e.ctrlKey || e.metaKey)) {
      const bar = cam.bars[pos]
      let near = MAGNET_REACH[pointer]
      let price: number | null = null
      for (const value of bar ? [bar[1], bar[2], bar[3], bar[4]] : []) {
        const d = Math.abs(cam.y(value) - y)
        if (d < near) {
          near = d
          price = value
        }
      }
      if (price !== null) return { time, price }
    }
    return { time, price: this.priceAt(y) }
  }

  private priceAt(y: number): number {
    return this.round(this.o.series.coordinateToPrice(y) ?? 0)
  }

  private round(price: number): number {
    const format = this.o.series.options().priceFormat as { minMove?: number }
    const step = format.minMove || 0.01
    // Dividing by the inverse avoids answers like 0.30000000000000004.
    const inverse = Math.round(1 / step)
    return inverse >= 1 && Math.abs(inverse * step - 1) < 1e-9
      ? Math.round(price * inverse) / inverse
      : Math.round(price / step) * step
  }

  private moved(d: Drawing, from: Px, to: Px, cam: Camera): Point[] {
    const snap = d.kind !== 'brush'
    const bars = (to.x - from.x) / cam.spacing
    const by = snap ? Math.round(bars) : bars
    const { series } = this.o
    const a = series.coordinateToPrice(from.y) ?? 0
    const b = series.coordinateToPrice(to.y) ?? 0
    // On a log scale the same distance in pixels is a ratio, so the shape keeps its look.
    const log = series.priceScale().options().mode === PriceScaleMode.Logarithmic && a > 0 && b > 0
    return d.points.map((p) => ({
      time: by === 0 ? p.time : shiftTime(cam.bars, cam.tf, cam.tf >= 86400 ? cam.align(p.time) : p.time, by, snap),
      price: b === a ? p.price : this.round(log ? p.price * (b / a) : p.price + b - a),
    }))
  }

  private aimAt(finger: Px, e: { ctrlKey: boolean; metaKey: boolean }): void {
    const cam = this.look()
    if (!cam || this.gesture?.type === 'drag') return
    if (this.gesture?.type === 'place') this.gesture.aiming = true
    this.aim = this.snap({ x: finger.x, y: finger.y - LIFT }, cam, 'touch', e)
    this.invalidate()
  }

  private make(kind: Kind, points: readonly Point[]): Drawing {
    // Only a Fibonacci tool has levels to colour.
    const { many, ...look } = this.style
    const style: Style =
      kind === 'text'
        ? { ...look, line: 'solid' }
        : kind === 'fib' || kind === 'fibext'
          ? { ...look, width: 1, many: many ?? true }
          : FINE.has(kind)
            ? { ...look, width: 1 }
            : look
    return { id: newId(), kind, points, style, text: kind === 'text' ? 'Text' : '', locked: false, hidden: false }
  }

  private commitPoint(): void {
    const kind = this.tool.peek()
    const cam = this.look()
    if (!kind || !this.aim || !cam) return
    const last = this.draft[this.draft.length - 1]
    // A double click must not make a drawing without length.
    if (last && last.time === this.aim.time && last.price === this.aim.price) return
    this.draft.push(this.aim)
    const { clicks } = TOOLS[kind]
    if (clicks !== 'free' && this.draft.length < clicks) {
      this.placed.value = this.draft.length
      this.invalidate()
      return
    }
    const points = kind === 'long' || kind === 'short' ? this.positionFrom(this.draft[0]!, kind, cam) : this.draft
    this.finish(this.make(kind, points))
  }

  /** A position starts out twice as wide in reward as in risk, sized to the current view. */
  private positionFrom(entry: Point, kind: 'long' | 'short', cam: Camera): Point[] {
    const y = cam.y(entry.price)
    const risk = Math.abs(this.priceAt(y + cam.h * 0.08) - entry.price)
    const side = kind === 'long' ? 1 : -1
    const pos = posOf(cam, entry.time) + Math.max(3, Math.round(Math.max(160, cam.w * 0.2) / cam.spacing))
    const time = Math.round(posToTime(cam.bars, cam.tf, pos))
    return [
      entry,
      { time, price: this.round(entry.price + side * risk * 2) },
      { time, price: this.round(entry.price - side * risk) },
    ]
  }

  private finish(d: Drawing): void {
    const added = this.report(this.store.peek()?.add(d))
    batch(() => {
      this.tool.value = null
      if (!added) return
      this.selectedId.value = d.id
      if (d.kind === 'text') this.writing.value = d.id
    })
  }

  private stroke(at: Px, cam: Camera): void {
    const g = this.gesture
    if (g?.type !== 'brush') return
    const last = g.path[g.path.length - 1]
    if (last && Math.hypot(at.x - last.x, at.y - last.y) < 2) return
    g.path.push({ x: at.x, y: at.y })
    // Strokes keep their position inside a bar, unlike every other tool.
    g.points.push({
      time: Math.round(posToTime(cam.bars, cam.tf, (at.x - cam.x0) / cam.spacing)),
      price: this.o.series.coordinateToPrice(at.y) ?? 0,
    })
    this.invalidate()
  }

  private finishStroke(g: Extract<Gesture, { type: 'brush' }>): void {
    let tolerance = 0.7
    let keep = simplify(g.path, tolerance)
    while (keep.length > MAX_BRUSH_POINTS) keep = simplify(g.path, (tolerance *= 1.6))
    if (keep.length < 2) return this.invalidate()
    const points = keep.map((i) => ({ time: g.points[i]!.time, price: Number(g.points[i]!.price.toPrecision(10)) }))
    if (points.every(valid)) this.report(this.store.peek()?.add(this.make('brush', points)))
  }

  private dropDraft(): void {
    this.draft = []
    this.aim = null
    this.placed.value = 0
    this.invalidate()
  }

  private cancelGesture(): void {
    const g = this.gesture
    this.gesture = null
    if (g?.type === 'drag') this.store.peek()?.revert()
    if (g) {
      this.aim = null
      this.invalidate()
    }
  }

  private report(ok: boolean | undefined): boolean {
    if (!ok) this.o.say('There is no room for more drawings on this symbol. Delete some first.')
    return ok === true
  }
}

const valid = (p: Point): boolean => Number.isFinite(p.time) && Number.isFinite(p.price)

function nearest(points: readonly Px[], at: Px, reach: number): number {
  let best = -1
  let near = Infinity
  points.forEach((p, i) => {
    // A square of twice the reach, so a finger gets the full 44 px.
    const d = Math.max(Math.abs(p.x - at.x), Math.abs(p.y - at.y))
    if (d <= reach && d < near) {
      best = i
      near = d
    }
  })
  return best
}

/** A lifting finger rolls a few pixels. When it was still just before, use where it was then. */
function steady(trail: readonly Spot[], end: Spot): Px {
  for (let i = trail.length - 1; i >= 0; i--) {
    const p = trail[i]!
    if (end.time - p.time < 60) continue
    return Math.hypot(end.x - p.x, end.y - p.y) < 6 ? p : end
  }
  return end
}

const circle = (p: Px, r: number): Px[] =>
  Array.from({ length: 25 }, (_, i) => ({ x: p.x + r * Math.cos((i / 12) * Math.PI), y: p.y + r * Math.sin((i / 12) * Math.PI) }))
const dot = (p: Px, color: string): Shape => ({ t: 'area', pts: circle(p, 4), color, alpha: 1 })
const ring = (p: Px): Shape[] => [{ t: 'line', pts: circle(p, 9), color: LINEN, width: 2, look: 'solid' }, dot({ ...p }, LINEN)]
