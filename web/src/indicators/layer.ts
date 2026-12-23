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
  type Time,
  type UTCTimestamp,
} from 'lightweight-charts'
import { signal } from '@preact/signals'
import { onFrame, cancelFrame } from '../lib/frame'
import type { BarTuple, Hours } from '../lib/types'
import { settingsOf, type IndicatorConfig } from './config'
import type { Indicators } from './engine'
import { paintFills, paintLines, visibleRange, type Drawn, type OutputStyle, type View } from './paint'
import type { Meta } from './types'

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
}

// The library's own green and rose stand for up and down, so they follow the chosen candle colours.
const LEAF = '#7cc36a'
const ROSE = '#e5657a'
export const themed = (color: string, look: { up: string; down: string }): string =>
  color === LEAF ? look.up : color === ROSE ? look.down : color

export function stylesOf(meta: Meta, config: IndicatorConfig, look: { up: string; down: string }): OutputStyle[] {
  return meta.outputs.map((o) => {
    const own = config.styles?.[o.id]
    return {
      color: own?.color ?? themed(o.color, look),
      down: themed(o.color_down, look),
      width: own?.width ?? 1.5,
      off: own?.off === true || o.plot === 'hidden',
    }
  })
}

class Item implements Drawn, ISeriesPrimitive<Time> {
  readonly meta: Meta
  readonly key: string
  readonly handle: number
  config: IndicatorConfig
  cols: Float64Array[]
  n = 0
  bars: readonly BarTuple[] = []
  extras: Drawn['extras'] = { offsets: [], segments: [] }
  styles: OutputStyle[] = []
  stale = true
  home: AnySeries | null = null
  anchor: ISeriesApi<'Line', Time> | null = null
  label: IPriceLine | null = null
  private readonly chart: Chart
  private readonly views: IPrimitivePaneView[]

  constructor(chart: Chart, meta: Meta, config: IndicatorConfig, key: string, handle: number) {
    this.chart = chart
    this.meta = meta
    this.config = config
    this.key = key
    this.handle = handle
    this.cols = meta.outputs.map(() => new Float64Array(0))
    const view = (zOrder: 'bottom' | 'normal', paint: typeof paintLines): IPrimitivePaneView => ({
      zOrder: () => zOrder,
      renderer: () => ({ draw: (target) => this.draw(target, paint) }),
    })
    this.views = [view('normal', paintLines)]
    if (meta.fills.length) this.views.unshift(view('bottom', paintFills))
  }

  paneViews(): readonly IPrimitivePaneView[] {
    return this.views
  }

  autoscaleInfo(from: Logical, to: Logical): AutoscaleInfo | null {
    const range = this.n ? visibleRange(this, from, to) : null
    return range && { priceRange: { minValue: range[0], maxValue: range[1] } }
  }

  /** The number shown on the price axis and first in the legend. */
  main(): number {
    const lineAt = this.meta.outputs.findIndex((o, k) => o.plot === 'line' && !this.styles[k]!.off)
    return lineAt >= 0 ? lineAt : 0
  }

  private draw(target: DrawTarget, paint: typeof paintLines): void {
    if (!this.n || !this.home) return
    const { home, chart } = this
    target.useBitmapCoordinateSpace(({ context, horizontalPixelRatio: hr, verticalPixelRatio: vr, bitmapSize, mediaSize }) => {
      const scale = chart.timeScale()
      const range = scale.getVisibleLogicalRange()
      if (!range) return
      const first = Math.floor(range.from)
      const x0 = scale.logicalToCoordinate(first as Logical)
      const x1 = scale.logicalToCoordinate((first + 1) as Logical)
      const y = priceLine(home, mediaSize.height)
      if (x0 === null || x1 === null || !y) return
      const spacing = (x1 - x0) * hr
      const view: View = {
        from: range.from,
        to: range.to,
        x: (i) => (x0 + 0.5) * hr + (i - first) * spacing,
        y: (v) => y(v) * vr,
        spacing,
        width: bitmapSize.width,
        height: bitmapSize.height,
        ratio: vr,
      }
      context.save()
      paint(context, this, view)
      context.restore()
    })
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
  private readonly chart: Chart
  private readonly candles: ISeriesApi<'Candlestick', Time>
  private readonly host: HTMLElement
  private lib: Indicators | null = null
  private items: Item[] = []
  private look: LayerLook | null = null
  private split: Record<string, number> = {}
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
    this.lib = lib
    this.look = look
    this.split = split
    const old = new Map(this.items.map((i) => [i.config.id, i]))
    const next: Item[] = []
    for (const config of configs) {
      const meta = lib.find(config.kind)
      if (!meta || config.off) continue
      const settings = settingsOf(meta, config)
      const key = JSON.stringify([config.kind, tfSeconds, market, settings])
      let item = old.get(config.id)
      if (item && item.key === key) {
        old.delete(config.id)
        item.config = config
      } else item = new Item(this.chart, meta, config, key, lib.engine.create(meta.id, settings, tfSeconds, market))
      item.styles = stylesOf(meta, config, look)
      next.push(item)
    }
    const ids = (list: readonly Item[]) => list.filter((i) => i.meta.pane === 'separate').map((i) => i.config.id + i.key)
    const samePanes = ids(this.items).join() === ids(next).join()
    for (const item of this.items) {
      if (old.get(item.config.id) === item || !samePanes) this.detach(item)
      if (old.get(item.config.id) === item) lib.engine.release(item.handle)
    }
    this.items = next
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
    if (!this.lib) return
    for (const item of this.items) {
      if (item.stale || from < item.n - 1) {
        this.compute(item, bars)
        continue
      }
      item.bars = bars
      let late = false
      for (let i = from; i < bars.length && !late; i++) {
        const values = this.lib.engine.update(item.handle, bars[i]!, item.cols.length)
        if (!values) late = true
        else this.put(item, i, values)
      }
      if (late) this.compute(item, bars)
      else this.settle(item)
    }
  }

  /** The outputs of one indicator at bar `i`, as drawn there. */
  values(id: string, i: number): { meta: Meta; styles: OutputStyle[]; values: number[] } | null {
    const item = this.items.find((x) => x.config.id === id)
    if (!item) return null
    const at = (col: Float64Array, k: number) => {
      const j = i - (item.extras.offsets[k] ?? 0)
      return j >= 0 && j < item.n ? col[j]! : NaN
    }
    return { meta: item.meta, styles: item.styles, values: item.cols.map(at) }
  }

  /** Pane heights as a share of the candle pane, after the person dragged a separator. Null when unchanged. */
  dragged(): Record<string, number> | null {
    const panes = this.chart.panes()
    const main = panes[0]?.getStretchFactor()
    if (!main || panes.length < 2) return null
    let changed = false
    const split = { ...this.split }
    this.separate().forEach((item, i) => {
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
    for (const item of this.items) this.lib?.engine.release(item.handle)
    this.items = []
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
    if (item.meta.pane === 'overlay') {
      if (item.home) return
      item.home = this.candles
      this.candles.attachPrimitive(item)
      return
    }
    const priceFormat = this.formatOf(item.meta)
    if (item.anchor) {
      item.anchor.applyOptions({ priceFormat })
      this.tag(item)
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
        priceFormat,
      },
      this.separate().indexOf(item) + 1,
    )
    anchor.priceScale().applyOptions({ autoScale: true, mode: 0, scaleMargins: { top: 0.2, bottom: 0.08 } })
    anchor.attachPrimitive(item)
    item.home = item.anchor = anchor
    if (!item.stale) this.settle(item, true)
  }

  private detach(item: Item): void {
    item.home?.detachPrimitive(item)
    if (item.anchor) this.chart.removeSeries(item.anchor)
    item.home = item.anchor = item.label = null
  }

  private formatOf(meta: Meta): PriceFormat {
    if (meta.format === 'volume') return { type: 'volume', precision: 2, minMove: 0.01 }
    if (meta.format === 'price') return this.look!.priceFormat
    return { type: 'price', precision: 2, minMove: 0.01 }
  }

  private stretch(): void {
    const panes = this.chart.panes()
    panes[0]?.setStretchFactor(1)
    this.separate().forEach((item, i) => panes[i + 1]?.setStretchFactor(this.share(item)))
  }

  private compute(item: Item, bars: readonly BarTuple[]): void {
    if (!this.lib) return
    const count = item.cols.length
    const all = this.lib.engine.compute(item.handle, bars, count)
    item.bars = bars
    item.stale = false
    item.n = 0
    if (all) {
      const n = bars.length
      item.cols = item.cols.map((_, k) => {
        const col = new Float64Array(n + 256)
        col.set(all.subarray(k * n, (k + 1) * n))
        return col
      })
      item.n = n
    }
    item.extras = this.lib.engine.extras(item.handle)
    this.settle(item, true)
  }

  private put(item: Item, i: number, values: Float64Array): void {
    if (i >= item.cols[0]!.length) {
      item.cols = item.cols.map((col) => {
        const longer = new Float64Array(col.length + 1024)
        longer.set(col)
        return longer
      })
    }
    for (let k = 0; k < values.length; k++) item.cols[k]![i] = values[k]!
    item.n = i + 1
  }

  /** After new numbers: moves the pane's own point and its axis label to the newest value. */
  private settle(item: Item, replace = false): void {
    if (item.meta.outputs.some((o) => o.plot === 'segment')) item.extras = this.lib!.engine.extras(item.handle)
    const last = item.bars[item.n - 1]
    if (!item.anchor) return
    if (!last) {
      item.anchor.setData([])
      return
    }
    const value = item.cols[item.main()]![item.n - 1]!
    const point = { time: last[0] as UTCTimestamp, value: Number.isNaN(value) ? 0 : value }
    if (replace) item.anchor.setData([point])
    else item.anchor.update(point)
    this.tag(item)
  }

  private tag(item: Item): void {
    const main = item.main()
    const value = item.n ? item.cols[main]![item.n - 1]! : NaN
    if (!item.anchor || Number.isNaN(value)) {
      if (item.label) item.anchor?.removePriceLine(item.label)
      item.label = null
      return
    }
    const line = { price: value, color: item.styles[main]!.color, lineVisible: false, axisLabelVisible: true, title: '' }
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
  }
}
