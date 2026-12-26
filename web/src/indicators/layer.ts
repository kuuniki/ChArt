import {
  LineSeries,
  type AutoscaleInfo,
  type IChartApiBase,
  type IPriceLine,
  type ISeriesApi,
  type ISeriesPrimitive,
  type IPrimitivePaneView,
  type Logical,
  type PriceFormat,
  type SeriesAttachedParameter,
  type Time,
  type UTCTimestamp,
} from 'lightweight-charts'
import { signal } from '@preact/signals'
import { lowerBound } from '../lib/bars'
import { onFrame, cancelFrame } from '../lib/frame'
import type { BarTuple, Hours } from '../lib/types'
import { stopWork, work } from '../lib/work'
import { settingsOf, type IndicatorConfig } from './config'
import { restartScript, type Indicators } from './engine'
import { seen } from './ink'
import { paintGround, paintLines, paintTop, visibleRange, type Drawn, type OutputStyle, type View } from './paint'
import { report } from './status'
import { NO_EXTRAS, NUMBERS, type About, type Dash, type Extras, type Mark, type Meta, type Place, type Plot, type Results, type Sign } from './types'
import type { IndicatorEngine } from './wasm'

type Chart = IChartApiBase<Time>
type AnySeries = ISeriesApi<'Line', Time> | ISeriesApi<'Candlestick', Time>
type DrawTarget = Parameters<NonNullable<ReturnType<IPrimitivePaneView['renderer']>>['draw']>[0]

/** Where a pane sits inside the chart, in CSS pixels. The candles have the id ''. */
export interface PaneBox {
  id: string
  top: number
  height: number
}

export interface LayerLook {
  up: string
  down: string
  priceFormat: PriceFormat
  symbol: About
  /** The candles are upside down, and what follows their direction goes with them. */
  flip: boolean
}

// The library's own green and rose stand for up and down, so they follow the chosen candle colours.
const LEAF = '#7cc36a'
const ROSE = '#e5657a'
export const themed = (color: string, look: { up: string; down: string }): string =>
  color === LEAF ? look.up : color === ROSE ? look.down : color

/** Outputs that are never on the chart themselves. */
const UNSEEN: ReadonlySet<Plot> = new Set(['hidden', 'alert', 'tint'])

export function stylesOf(meta: Meta, config: IndicatorConfig, look: { up: string; down: string }, looks: Extras['looks'] = []): OutputStyle[] {
  return meta.outputs.map((o) => {
    const own = config.styles?.[o.id]
    const found = Object.fromEntries(looks.filter((l) => l.output === o.id).map((l) => [l.what, l.value])) as {
      color?: string
      width?: number
      style?: Plot
      dash?: Dash
      base?: number
      place?: Place
      sign?: Sign
      size?: number
      ink?: string
      char?: string
      show_last?: number
      display?: number
    }
    const hidden = typeof found.display === 'number' ? (found.display & 1) === 0 : o.off
    return {
      plot: found.style ?? o.plot,
      color: own?.color ?? themed(found.color ?? o.color, look),
      down: themed(o.color_down, look),
      own: own?.color !== undefined,
      width: own?.width ?? found.width ?? (o.width || 1.5),
      off: (own?.off ?? hidden) || UNSEEN.has(o.plot),
      gone: own?.off === true,
      dash: found.dash ?? o.dash,
      base: found.base ?? o.base,
      mark: o.mark && {
        sign: found.sign ?? o.mark.sign,
        place: found.place ?? o.mark.place,
        size: found.size ?? o.mark.size,
        ink: found.ink ?? o.mark.ink,
        text: found.char === undefined ? o.mark.text : [found.char, ...o.mark.text.split('\n').slice(1)].join('\n'),
      } satisfies Mark,
      last: Math.max(0, found.show_last ?? 0),
    }
  })
}

/** The distance from the edge for a table, in CSS pixels, and a note of its height for those that come after it. */
type Stack = (item: Item, main: boolean, place: string, height: number) => number

/** Between a table and the edge or the next one. */
const GAP = 8
/** What the chart itself has in its corners: names, buttons, the logo. */
const CORNER = 40
/** The height of a shut panel: its line of names. The chart library goes no lower. */
const FOLDED = 30
/** A shut panel's scale says nothing. */
const UNLABELLED: PriceFormat = { type: 'custom', formatter: () => '', minMove: 0.01 }

/** What an indicator draws in one pane. */
class Face implements ISeriesPrimitive<Time> {
  private readonly item: Item
  /** Over the candles. */
  readonly main: boolean
  readonly home: AnySeries
  private readonly views: IPrimitivePaneView[]
  redraw: () => void = () => {}

  private readonly stack: Stack

  constructor(item: Item, home: AnySeries, main: boolean, stack: Stack) {
    this.item = item
    this.stack = stack
    this.home = home
    this.main = main
    const view = (zOrder: 'bottom' | 'normal' | 'top', paint: typeof paintLines): IPrimitivePaneView => ({
      zOrder: () => zOrder,
      renderer: () => ({ draw: (target) => this.draw(target, paint) }),
    })
    const { outputs, fills } = item.meta
    this.views = [view('normal', paintLines)]
    if (fills.length || outputs.some((o) => o.plot === 'background')) this.views.unshift(view('bottom', paintGround))
    if (outputs.some((o) => o.id === 'tables')) this.views.push(view('top', paintTop))
  }

  attached(chart: SeriesAttachedParameter<Time>): void {
    this.redraw = () => chart.requestUpdate()
  }

  detached(): void {
    this.redraw = () => {}
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return this.views
  }

  autoscaleInfo(from: Logical, to: Logical): AutoscaleInfo | null {
    const { item } = this
    const range = item.n ? visibleRange(item, from - item.shift, to - item.shift, this.main) : null
    return range && { priceRange: { minValue: range[0], maxValue: range[1] } }
  }

  private draw(target: DrawTarget, paint: typeof paintLines): void {
    const { item, home } = this
    if (!item.n || (!this.main && item.config.folded)) return
    target.useBitmapCoordinateSpace(({ context, horizontalPixelRatio: hr, verticalPixelRatio: vr, bitmapSize, mediaSize }) => {
      const scale = item.chart.timeScale()
      const range = scale.getVisibleLogicalRange()
      if (!range) return
      const first = Math.floor(range.from)
      const x0 = scale.logicalToCoordinate(first as Logical)
      const x1 = scale.logicalToCoordinate((first + 1) as Logical)
      const y = priceLine(home, mediaSize.height)
      if (x0 === null || x1 === null || !y) return
      const spacing = (x1 - x0) * hr
      const { shift } = item
      const everything = item.meta.pane === 'overlay'
      const view: View = {
        from: range.from - shift,
        to: range.to - shift,
        x: (i) => (x0 + 0.5) * hr + (i + shift - first) * spacing,
        y: (v) => y(v) * vr,
        spacing,
        width: bitmapSize.width,
        height: bitmapSize.height,
        ratio: vr,
        flip: home.priceScale().options().invertScale,
        here: (main) => everything || main === this.main,
        table: (place, height) => this.stack(item, this.main, place, height / vr) * vr,
      }
      context.save()
      paint(context, item, view)
      context.restore()
    })
  }
}

class Item implements Drawn {
  readonly chart: Chart
  readonly meta: Meta
  readonly at: ReadonlyMap<string, number>
  readonly key: string
  readonly engine: IndicatorEngine
  readonly handle: number
  config: IndicatorConfig
  cols: Float64Array[]
  n = 0
  bars: readonly BarTuple[] = []
  extras: Extras = NO_EXTRAS
  styles: OutputStyle[] = []
  /** Has not run yet. */
  stale = true
  /** Why it cannot go on. */
  failed: string | null = null
  /** Bars that came in front since the numbers on screen were made. */
  shift = 0
  /** The run over all bars, while it is not done. */
  job: (() => boolean) | null = null
  /** The first bar that changed since the last run. */
  behind = Infinity
  /** Milliseconds that a new price takes, and when that was last. */
  cost = 0
  ranAt = 0
  timer = 0
  faces: Face[] = []
  /** Heights of its tables by their place. */
  readonly tables = new Map<string, number>()
  anchor: ISeriesApi<'Line', Time> | null = null
  label: IPriceLine | null = null

  constructor(chart: Chart, meta: Meta, config: IndicatorConfig, key: string, engine: IndicatorEngine, handle: number) {
    this.chart = chart
    this.meta = meta
    this.at = new Map(meta.outputs.map((o, k) => [o.id, k]))
    this.config = config
    this.key = key
    this.engine = engine
    this.handle = handle
    this.cols = meta.outputs.map(() => new Float64Array(0))
  }

  get isScript(): boolean {
    return this.meta.group === 'script'
  }

  /** The number shown on the price axis and first in the legend. */
  main(): number {
    const found = this.meta.outputs.findIndex((o, k) => NUMBERS.has(o.plot) && !this.styles[k]!.off && !o.main)
    return Math.max(0, found)
  }

  stop(): void {
    if (this.job) stopWork(this.job)
    this.job = null
    clearTimeout(this.timer)
    this.timer = 0
  }
}

/** Price to pixel. On a plain scale that is one multiplication instead of a trip through the library. */
function priceLine(series: AnySeries, height: number): ((v: number) => number) | null {
  const top = series.coordinateToPrice(0)
  const bottom = series.coordinateToPrice(height)
  if (top === null || bottom === null || top === bottom) return null
  const middle = series.priceToCoordinate((top + bottom) / 2)
  if (middle !== null && Math.abs(middle - height / 2) < 0.05) {
    const slope = height / (bottom - top)
    return (v) => (v - top) * slope
  }
  return (v) => series.priceToCoordinate(v) ?? -1e4
}

/** All indicators of one chart: calculates them, draws them, and keeps their panes. */
export class IndicatorLayer {
  readonly panes = signal<PaneBox[]>([])
  /** Where the names of the indicators over the candles end. */
  head = 25
  /** The colours of the candles changed without a new price. */
  onCandles: () => void = () => {}
  private readonly chart: Chart
  private readonly candles: ISeriesApi<'Candlestick', Time>
  private readonly host: HTMLElement
  private items: Item[] = []
  /** Those that colour the candles, with the output that does it. */
  private painters: { item: Item; k: number }[] = []
  private look: LayerLook | null = null
  private split: Record<string, number> = {}
  /** The height the panels had when their weights were set. A shut one is set again when that changes. */
  private stretched = 0
  private readonly watched = new WeakSet<Element>()
  private readonly watchPanes = new ResizeObserver(() => onFrame(this.readPanes))

  constructor(chart: Chart, candles: ISeriesApi<'Candlestick', Time>, host: HTMLElement) {
    this.chart = chart
    this.candles = candles
    this.host = host
  }

  /** Brings the chart in line with `configs`. Whatever did not change keeps its numbers. */
  configure(
    lib: Indicators,
    configs: readonly IndicatorConfig[],
    tfSeconds: number,
    market: Hours,
    look: LayerLook,
    split: Record<string, number>,
  ): void {
    this.look = look
    this.split = split
    const old = new Map(this.items.map((i) => [i.config.id, i]))
    const next: Item[] = []
    for (const config of configs) {
      const meta = lib.find(config.kind)
      if (!meta || config.off) continue
      const settings = settingsOf(meta, config)
      const symbol = meta.group === 'script' ? look.symbol : undefined
      const engine = lib.engine(config.kind)
      const key = JSON.stringify([config.kind, tfSeconds, market, settings, symbol])
      let item = old.get(config.id)
      // A script that was fetched anew has another description.
      if (item && item.key === key && item.meta === meta) {
        old.delete(config.id)
        item.config = config
      } else {
        try {
          item = new Item(this.chart, meta, config, key, engine, engine.create(meta.id, settings, tfSeconds, market, symbol))
        } catch (error) {
          report(config.id, { error: (error as Error).message, notes: [], looks: [] })
          continue
        }
      }
      item.styles = stylesOf(meta, config, look, item.extras.looks)
      next.push(item)
    }
    const ids = (list: readonly Item[]) => list.filter((i) => i.meta.pane === 'separate').map((i) => i.config.id + i.key)
    const samePanes = ids(this.items).join() === ids(next).join()
    for (const item of this.items) {
      if (old.get(item.config.id) === item || !samePanes) this.detach(item)
      if (old.get(item.config.id) === item) this.release(item)
    }
    for (const id of old.keys()) if (!next.some((i) => i.config.id === id)) report(id, null)
    this.items = next
    const painted = this.painters.length > 0
    this.painters = next.flatMap((item) => {
      const k = item.meta.outputs.findIndex((o, i) => o.plot === 'candles' && !item.styles[i]!.off)
      return k < 0 ? [] : [{ item, k }]
    })
    if (painted || this.painters.length) this.onCandles()
    for (const item of next) this.attach(item)
    this.stretch()
    onFrame(this.readPanes)
  }

  /** Runs every indicator over all bars, or only the new ones when `onlyStale`. */
  rebuild(bars: readonly BarTuple[], onlyStale = false): void {
    for (const item of this.items) if (item.stale || !onlyStale) this.compute(item, bars)
  }

  /** Bars from index `from` onwards changed or were added. */
  update(bars: readonly BarTuple[], from: number): void {
    for (const item of this.items) {
      item.bars = bars
      item.behind = Math.min(item.behind, from)
      this.follow(item)
    }
  }

  /** What came of a strategy. Null while it still runs, and for everything that is not one. */
  results(id: string): Results | null {
    const item = this.items.find((i) => i.config.id === id)
    return item && !item.stale && !item.job && !item.failed ? item.engine.results(item.handle) : null
  }

  /** The colour that indicators give a candle, if any. */
  candleColor(i: number): string | undefined {
    let color: string | undefined
    for (const { item, k } of this.painters) {
      const output = item.meta.outputs[k]!
      const style = item.styles[k]!
      const j = i - item.shift - (item.extras.offsets[k] ?? 0)
      const v = j >= 0 && j < item.n ? item.cols[k]![j]! : NaN
      if (output.coloring === 'packed') {
        const own = seen(v)
        if (own) color = style.own ? style.color : own
      } else if (v) color = v > 0 ? style.color : style.down
    }
    return color
  }

  get paintsCandles(): boolean {
    return this.painters.length > 0
  }

  /** The outputs of one indicator at bar `i`, as drawn there. Those without a number of their own are NaN. */
  values(id: string, i: number): { meta: Meta; styles: OutputStyle[]; values: number[]; colors: (string | null)[] } | null {
    const item = this.items.find((x) => x.config.id === id)
    if (!item) return null
    const place = (k: number) => i - item.shift - (item.extras.offsets[k] ?? 0)
    const values = item.meta.outputs.map((o, k) => {
      const j = place(k)
      return NUMBERS.has(o.plot) && j >= 0 && j < item.n ? item.cols[k]![j]! : NaN
    })
    const colors = item.meta.outputs.map((o, k) => {
      const tint = !item.styles[k]!.own && o.tint ? item.cols[item.at.get(o.tint)!]![place(k)] : undefined
      return tint === undefined ? null : seen(tint)
    })
    return { meta: item.meta, styles: item.styles, values, colors }
  }

  /** Pane heights as a share of the candle pane, after the person dragged a separator. Null when unchanged. */
  dragged(): Record<string, number> | null {
    const panes = this.chart.panes()
    const main = panes[0]?.getStretchFactor()
    if (!main || panes.length < 2) return null
    let changed = false
    const split = { ...this.split }
    this.separate().forEach((item, i) => {
      if (item.config.folded) return
      const share = (panes[i + 1]?.getStretchFactor() ?? 0) / main
      if (!share || Math.abs(share - this.share(item)) < 0.01) return
      split[item.config.id] = Number(share.toFixed(3))
      changed = true
    })
    return changed ? split : null
  }

  destroy(): void {
    cancelFrame(this.readPanes)
    this.watchPanes.disconnect()
    for (const item of this.items) this.release(item)
    this.items = []
    this.painters = []
  }

  private release(item: Item): void {
    item.stop()
    try {
      item.engine.release(item.handle)
    } catch {
      // Its engine broke before.
    }
  }

  /** Tables of several scripts often want the same corner, so they go under each other. */
  private readonly stack: Stack = (item, main, place, height) => {
    item.tables.set(place, height)
    const [down, across] = place.split('_')
    let taken = GAP
    // On a phone there is no room for a table next to the names, and the buttons stand below the chart.
    const narrow = this.host.clientWidth < 600
    if (down === 'top' && (across === 'left' || narrow)) taken = main ? this.head : 28
    if (down === 'bottom' && across === 'right' && main && !narrow) taken = CORNER
    if (down === 'bottom' && across === 'left' && (main ? !this.separate().length : this.separate().at(-1) === item)) taken = CORNER
    if (down === 'middle') taken = 0
    // Only what belongs over the candles shares a pane with others.
    if (main) for (const other of this.items) {
      if (other === item) break
      const above = other.styles[other.at.get('tables') ?? -1]?.off ? undefined : other.tables.get(place)
      if (above) taken += above + GAP
    }
    return taken
  }

  private separate(): Item[] {
    return this.items.filter((i) => i.meta.pane === 'separate')
  }

  private share(item: Item): number {
    const saved = this.split[item.config.id]
    if (saved && saved >= 0.05 && saved <= 5) return saved
    return this.separate().length > 2 ? 0.24 : 0.32
  }

  private attach(item: Item): void {
    const put = (home: AnySeries, main: boolean) => {
      const face = new Face(item, home, main, this.stack)
      home.attachPrimitive(face)
      item.faces.push(face)
    }
    if (item.meta.pane === 'overlay') {
      if (!item.faces.length) put(this.candles, true)
      return
    }
    const priceFormat = this.formatOf(item.meta)
    // Volume, ATR and their like say how much, not which way: upside down they would only read wrong.
    const upright = item.meta.upright || (item.isScript && item.meta.format === 'volume')
    const invertScale = this.look!.flip && !upright
    if (item.anchor) {
      item.anchor.priceScale().applyOptions({ invertScale })
      item.anchor.applyOptions({ priceFormat: item.config.folded ? UNLABELLED : priceFormat })
      this.tag(item)
      this.redraw(item)
      return
    }
    // A pane needs a series for its price axis. This one holds single points and draws nothing itself.
    const anchor = this.chart.addSeries(
      LineSeries,
      {
        lineVisible: false,
        crosshairMarkerVisible: false,
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: item.config.folded ? UNLABELLED : priceFormat,
      },
      this.separate().indexOf(item) + 1,
    )
    anchor.priceScale().applyOptions({ autoScale: true, mode: 0, invertScale, scaleMargins: { top: 0.2, bottom: 0.08 }, entireTextOnly: true })
    item.anchor = anchor
    put(anchor, false)
    // Drawings only say where they belong once they are there.
    if (item.isScript || item.meta.outputs.some((o) => o.main)) put(this.candles, true)
    if (!item.stale) this.point(item, true)
  }

  private detach(item: Item): void {
    for (const face of item.faces) face.home.detachPrimitive(face)
    if (item.anchor) this.chart.removeSeries(item.anchor)
    item.faces = []
    item.anchor = item.label = null
  }

  private formatOf(meta: Meta): PriceFormat {
    if (meta.format === 'volume') return { type: 'volume', precision: 2, minMove: 0.01 }
    if (meta.format === 'price') return this.look!.priceFormat
    return { type: 'price', precision: 2, minMove: 0.01 }
  }

  private stretch(): void {
    const panes = this.chart.panes()
    const separate = this.separate()
    const open = separate.filter((i) => !i.config.folded)
    const shut = separate.length - open.length
    // Weights that give each shut panel its one line, and share the rest out as before.
    const total = open.reduce((sum, i) => sum + this.share(i), 1)
    const height = panes.reduce((sum, p) => sum + p.getHeight(), 0)
    this.stretched = height
    const line = height > shut * FOLDED * 2 ? (FOLDED * total) / (height - shut * FOLDED) : 0.05
    panes[0]?.setStretchFactor(1)
    separate.forEach((item, i) => panes[i + 1]?.setStretchFactor(item.config.folded ? line : this.share(item)))
  }

  /** Runs over all bars. A long one goes on in the next frames, with the old numbers still on screen. */
  private compute(item: Item, bars: readonly BarTuple[]): void {
    item.stop()
    if (item.failed) return
    const first = item.bars[0]?.[0]
    const moved = first === undefined ? 0 : lowerBound(bars, first)
    if (item.n && bars[moved]?.[0] === first) item.shift += moved
    else item.n = item.shift = 0
    item.bars = bars
    item.stale = false
    item.behind = Infinity
    const n = bars.length
    let count = 64
    const part = () => {
      try {
        const start = performance.now()
        const left = item.engine.advance(item.handle, count)
        const took = performance.now() - start
        if (took < 1) count = Math.min(count * 2, 8192)
        else if (took > 3) count = Math.max(1, count >> 1)
        if (left > 0) return false
        item.job = null
        this.finish(item, left < 0 ? null : item.engine.result(item.handle, n, item.cols.length), n)
      } catch {
        item.job = null
        this.fail(item)
      }
      return true
    }
    try {
      item.engine.begin(item.handle, bars)
    } catch {
      this.fail(item)
      return
    }
    item.job = part
    const early = performance.now()
    work(part)
    if (!item.job) item.cost = n ? (performance.now() - early) / n : 0
  }

  private finish(item: Item, all: Float64Array | null, n: number): void {
    item.n = item.shift = 0
    if (all) {
      item.cols = item.cols.map((_, k) => {
        const col = new Float64Array(n + 256)
        col.set(all.subarray(k * n, (k + 1) * n))
        return col
      })
      item.n = n
    }
    this.learn(item)
    this.point(item, true)
    if (this.painters.some((p) => p.item === item)) this.onCandles()
    // Prices that came while it ran.
    if (item.behind < Infinity) this.follow(item)
    this.redraw(item)
  }

  /** Takes in new prices, now or, when that is much work, a little later. */
  private follow(item: Item): void {
    if (item.job || item.failed || item.timer || item.behind === Infinity) return
    const { bars } = item
    if (item.stale || item.behind < item.n - 1 || item.shift) {
      this.compute(item, bars)
      return
    }
    const start = performance.now()
    const rest = item.cost > 1 ? item.cost * 10 - (start - item.ranAt) : 0
    if (rest > 0 && bars.length === item.n) {
      item.timer = window.setTimeout(() => {
        item.timer = 0
        this.follow(item)
        this.redraw(item)
      }, rest)
      return
    }
    let late = false
    try {
      for (let i = item.behind; i < bars.length && !late; i++) {
        const made = item.engine.update(item.handle, bars[i]!, item.cols.length)
        if (!made) late = true
        else this.put(item, i, made)
      }
      item.behind = Infinity
      if (late) {
        this.compute(item, bars)
        return
      }
      if (item.isScript || item.meta.outputs.some((o) => o.plot === 'segment' || o.plot === 'shape')) this.learn(item)
    } catch {
      this.fail(item)
      return
    }
    this.point(item)
    item.ranAt = performance.now()
    item.cost = item.cost * 0.8 + (item.ranAt - start) * 0.2
  }

  /** What belongs to the whole run: drawings, and looks that depend on it. */
  private learn(item: Item): void {
    const before = item.extras
    item.extras = item.engine.extras(item.handle)
    if (item.tables.size && !item.extras.shapes.some((s) => s.form === 'table')) item.tables.clear()
    if (item.extras.looks.length || before.looks.length) item.styles = stylesOf(item.meta, item.config, this.look!, item.extras.looks)
    if (item.isScript) report(item.config.id, item.extras)
  }

  /** The engine itself broke. That should not happen, but a script can ask for more than there is. */
  private fail(item: Item): void {
    item.stop()
    item.n = 0
    item.failed = 'This script needs more memory than there is, or goes too deep. It was stopped.'
    report(item.config.id, { error: item.failed, notes: [], looks: [] })
    if (item.isScript) void restartScript(item.config.kind, item.engine)
    this.redraw(item)
  }

  private redraw(item: Item): void {
    for (const face of item.faces) face.redraw()
  }

  private put(item: Item, i: number, made: { row: Float64Array; closed: Float64Array | null }): void {
    if (i >= item.cols[0]!.length) {
      item.cols = item.cols.map((col) => {
        const longer = new Float64Array(col.length + 1024)
        longer.set(col)
        return longer
      })
    }
    item.cols.forEach((col, k) => {
      col[i] = made.row[k]!
      if (made.closed && i > 0) col[i - 1] = made.closed[k]!
    })
    item.n = i + 1
  }

  /** After new numbers: moves the pane's own point and its axis label to the newest value. */
  private point(item: Item, replace = false): void {
    if (!item.anchor) return
    const last = item.bars[item.n - 1]
    if (!last) {
      item.anchor.setData([])
      return
    }
    const col = item.cols[item.main()]!
    let at = item.n - 1
    while (at > 0 && Number.isNaN(col[at]!)) at--
    const point = { time: last[0] as UTCTimestamp, value: Number.isNaN(col[at]!) ? 0 : col[at]! }
    if (replace) item.anchor.setData([point])
    else item.anchor.update(point)
    this.tag(item)
  }

  private tag(item: Item): void {
    const main = item.main()
    const value = item.n && !item.styles[main]!.off && !item.config.folded ? item.cols[main]![item.n - 1]! : NaN
    if (!item.anchor || Number.isNaN(value) || !NUMBERS.has(item.meta.outputs[main]!.plot)) {
      if (item.label) item.anchor?.removePriceLine(item.label)
      item.label = null
      return
    }
    const line = { price: value, color: item.styles[main]!.color.slice(0, 7), lineVisible: false, axisLabelVisible: true, title: '' }
    if (item.label) item.label.applyOptions(line)
    else item.label = item.anchor.createPriceLine(line)
  }

  readonly readPanes = (): void => {
    const panes = this.chart.panes()
    const ids = ['', ...this.separate().map((i) => i.config.id)]
    let top = 0
    const boxes = panes.map((pane, i): PaneBox => {
      const box = { id: ids[i] ?? '', top, height: pane.getHeight() }
      top += box.height + 1
      const el = pane.getHTMLElement()
      // Observing an element twice reports it again, which would never end.
      if (el && !this.watched.has(el)) {
        this.watched.add(el)
        this.watchPanes.observe(el)
      }
      return box
    })
    // Buttons that belong to the candles sit above everything that is below them.
    const below = boxes.length > 1 ? `${this.host.clientHeight - boxes[0]!.height}px` : ''
    this.host.parentElement?.style.setProperty('--below', below)
    if (JSON.stringify(boxes) !== JSON.stringify(this.panes.peek())) this.panes.value = boxes
    // A shut panel keeps its one line when the chart changes size.
    const height = panes.reduce((sum, p) => sum + p.getHeight(), 0)
    if (Math.abs(height - this.stretched) > 2 && this.separate().some((i) => i.config.folded)) this.stretch()
  }
}
