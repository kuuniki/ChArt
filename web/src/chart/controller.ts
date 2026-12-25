import {
  AreaSeries,
  BarSeries,
  CandlestickSeries,
  ColorType,
  createChartEx,
  CrosshairMode,
  HistogramSeries,
  LineSeries,
  LineStyle,
  PriceScaleMode,
  type AutoscaleInfo,
  type CandlestickData,
  type DeepPartial,
  type IChartApiBase,
  type IPriceLine,
  type ISeriesApi,
  type LineData,
  type LogicalRange,
  type MouseEventParams,
  type Time,
  type TimeScaleOptions,
  type UTCTimestamp,
} from 'lightweight-charts'
import { signal } from '@preact/signals'
import { barsNeeded, type IndicatorConfig } from '../indicators/config'
import type { Indicators } from '../indicators/engine'
import type { About } from '../indicators/types'
import { IndicatorLayer } from '../indicators/layer'
import { DrawingLayer, type DrawingLayerOptions } from '../draw/index'
import { plainId } from '../data/market'
import type { BarSource, Reach } from '../data/series'
import { lowerBound } from '../lib/bars'
import { forexDay } from '../lib/newyork'
import { formatAxisMark, formatPrice, formatStamp, guessTick, type Zone } from '../lib/format'
import { cancelFrame, inTurn, onFrame } from '../lib/frame'
import { isDaily, tfSeconds } from '../lib/timeframe'
import type { BarTuple, Hours } from '../lib/types'
import { withAlpha, type CandleColors } from './colors'
import { AlertLines } from './alert-lines'
import { drawPicture } from './picture'
import { joinCrosshair, shareCrosshair, type CrosshairPoint } from './crosshair'
import { closesAt, type Rival } from './rivals'
import { ZonedTimeScale } from './timescale'
import { heikin, type Averaged, type ChartType } from './types'

const FONT = "'Atkinson Hyperlegible Next Variable', sans-serif"
const OLDER_MARGIN = 120
const MAX_STEPS = 60
const CLEAR = 'rgba(0,0,0,0)'
const LINE = '#ece6ee'

export interface Look {
  colors: CandleColors
  type: ChartType
  zone: Zone
  log: boolean
  flip: boolean
  logo: boolean
  fontSize: number
  linkCrosshair: boolean
  volume: boolean
  /** Decides where a trading day begins for VWAP and pivots. */
  market: Hours
  /** Scripts can ask what they are drawn on. */
  symbol: Omit<About, 'tick'>
}

export interface Reading {
  bar: BarTuple | null
  previous: BarTuple | null
  last: BarTuple | null
  hovering: boolean
  tick: number
  /** The bar's volume is not all of the market's. */
  partial: boolean
  /** Index of `bar` in the series; -1 without bars. */
  index: number
  /** The price under a crosshair that a finger left on the candles. Null for a mouse, which has its own menu. */
  aim: number | null
}

/** Another symbol, drawn as a line. */
interface RivalLine extends Rival {
  source: BarSource
  line: ISeriesApi<'Line', Time>
  tag: IPriceLine | null
  closes: number[]
  dirtyFrom: number
  drawnLast: number
  reaching: boolean
  stop: () => void
}

/** Owns one Lightweight Charts instance. Live data goes from the series to the canvas without the UI framework. */
export class ChartController {
  readonly away = signal(false)
  readonly atStart = signal(false)
  readonly autoScale = signal(true)
  onReading: (r: Reading) => void = () => {}
  onSplit: (split: Record<string, number>) => void = () => {}
  /** A bar was pressed. */
  onPress: (time: number) => void = () => {}
  readonly layer: IndicatorLayer
  readonly drawings: DrawingLayer
  readonly alerts: AlertLines

  private readonly host: HTMLElement
  private readonly scale = new ZonedTimeScale()
  private readonly chart: IChartApiBase<Time>
  private readonly candles: ISeriesApi<'Candlestick', Time>
  /** Draws the prices when they are not candles. The candles stay, unseen: everything else is measured on them. */
  private face: ISeriesApi<'Bar' | 'Line' | 'Area', Time> | null = null
  private readonly averages: Averaged[] = []
  private rivals: RivalLine[] = []
  private readonly volume: ISeriesApi<'Histogram', Time>
  private readonly undo: (() => void)[] = []
  private look: Look
  private series: BarSource | null = null
  private pointer: { x: number; y: number } | null = null
  private stopSeries: () => void = () => {}
  private tick: number | null = null
  private usedTick = 0
  private priceLine: IPriceLine | null = null
  private axis = 0
  private rebuild = false
  private recolor = false
  private fresh = true
  private dirtyFrom = Infinity
  private drawnLast = -Infinity
  private hoverTime: number | null = null
  private finger = false
  /** Height of the finger's crosshair in the candle pane. */
  private aimY: number | null = null
  private pendingPeer: CrosshairPoint | null | undefined
  private sharing = false
  private keepRange: LogicalRange | null = null
  private visible = false
  private size: { w: number; h: number } | null = null
  private volumeUp = ''
  private volumeDown = ''
  private partialUp = ''
  private partialDown = ''
  private wanted: { lib: Indicators; configs: readonly IndicatorConfig[]; split: Record<string, number> } | null = null

  constructor(host: HTMLElement, look: Look, drawing: Pick<DrawingLayerOptions, 'tool' | 'magnet' | 'say'>) {
    this.host = host
    this.look = look
    this.chart = createChartEx<Time, ZonedTimeScale>(host, this.scale, {
      width: Math.max(1, host.clientWidth),
      height: Math.max(1, host.clientHeight),
      layout: {
        background: { type: ColorType.Solid, color: '#1b1820' },
        textColor: '#a89fb1',
        fontFamily: FONT,
        fontSize: look.fontSize,
        attributionLogo: look.logo,
        panes: { separatorColor: '#383241', separatorHoverColor: '#4a4256' },
      },
      grid: { vertLines: { color: '#29242f' }, horzLines: { color: '#29242f' } },
      crosshair: {
        mode: CrosshairMode.Normal,
        vertLine: { color: '#a89fb1', width: 1, style: LineStyle.Dotted, labelBackgroundColor: '#4a4256' },
        horzLine: { color: '#a89fb1', width: 1, style: LineStyle.Dotted, labelBackgroundColor: '#4a4256' },
      },
      // A price at the very top or bottom is left out when it would be cut in half.
      rightPriceScale: { borderColor: '#383241', scaleMargins: { top: 0.12, bottom: 0.2 }, minimumWidth: 56, entireTextOnly: true },
      timeScale: { borderColor: '#383241', rightOffset: 6, minBarSpacing: 0.8 },
      localization: { locale: 'en-US' },
    })
    this.candles = this.chart.addSeries(CandlestickSeries, {
      borderVisible: false,
      // The built-in label shows the last bar on screen, which is wrong as soon as you scroll back.
      lastValueVisible: false,
      priceLineVisible: false,
      autoscaleInfoProvider: (own: () => AutoscaleInfo | null) => (this.closesOnly ? null : own()),
    })
    this.volume = this.chart.addSeries(HistogramSeries, {
      priceScaleId: '',
      priceFormat: { type: 'volume' },
      lastValueVisible: false,
      priceLineVisible: false,
    })
    this.volume.priceScale().applyOptions({ scaleMargins: { top: 0.84, bottom: 0 } })
    this.layer = new IndicatorLayer(this.chart, this.candles, host)
    this.layer.onCandles = () => {
      this.recolor = true
      onFrame(this.draw)
    }
    // Before the drawings: where both are under the mouse, the alert is on top.
    this.alerts = new AlertLines(host, this.candles, () => drawing.tool.peek() !== null)
    this.drawings = new DrawingLayer({
      ...drawing,
      chart: this.chart,
      series: this.candles,
      host,
      bars: () => this.series?.bars ?? [],
      tfSeconds: () => tfSeconds(this.series?.tf ?? '1h'),
      formatTime: (t) => formatStamp(t, this.look.zone, this.scale.daily),
      align: (t) => (this.look.market === 'forex' ? forexDay(t) : t),
    })
    this.applyLook(look)

    this.chart.timeScale().subscribeVisibleLogicalRangeChange(this.onRange)
    // The plot changes width when longer prices widen the axis; the overlay buttons sit against it.
    this.chart.timeScale().subscribeSizeChange(() => onFrame(this.readFrame))
    this.chart.subscribeCrosshairMove(this.onCrosshair)
    this.chart.subscribeClick((e) => {
      if (e.time !== undefined) this.onPress(Number(e.time))
    })

    const watchSize = new ResizeObserver(([entry]) => {
      const box = entry!.contentRect
      if (box.width < 1 || box.height < 1) return
      this.size = { w: Math.floor(box.width), h: Math.floor(box.height) }
      onFrame(this.draw)
    })
    watchSize.observe(host)
    const watchView = new IntersectionObserver(([entry]) => {
      this.visible = entry!.isIntersecting
      if (this.visible) onFrame(this.draw)
    })
    watchView.observe(host)

    // The library switches auto scale off by itself when the price axis is dragged, without an event.
    const readScale = () => onFrame(this.readScale)
    // The same goes for dragging the line between two panes.
    const readSplit = () => onFrame(this.readSplit)
    window.addEventListener('pointerup', readSplit)
    this.undo.push(() => window.removeEventListener('pointerup', readSplit))
    for (const type of ['pointerup', 'dblclick', 'wheel', 'touchend'] as const) {
      host.addEventListener(type, readScale, { passive: true })
      this.undo.push(() => host.removeEventListener(type, readScale))
    }
    const track = (e: PointerEvent) => {
      this.finger = e.pointerType !== 'mouse'
      this.pointer = e.pointerType === 'mouse' ? { x: e.clientX, y: e.clientY } : null
    }
    const forget = () => {
      this.pointer = null
    }
    const touched = (e: PointerEvent) => {
      this.finger = e.pointerType !== 'mouse'
    }
    host.addEventListener('pointerdown', touched, { passive: true })
    this.undo.push(() => host.removeEventListener('pointerdown', touched))
    host.addEventListener('pointermove', track, { passive: true })
    host.addEventListener('pointerleave', forget)
    this.undo.push(
      () => host.removeEventListener('pointermove', track),
      () => host.removeEventListener('pointerleave', forget),
      () => watchSize.disconnect(),
      () => watchView.disconnect(),
      joinCrosshair(this),
    )
  }

  setSeries(series: BarSource): void {
    if (this.series === series) return
    this.stopSeries()
    this.series = series
    this.hoverTime = null
    this.aimY = null
    this.scale.daily = isDaily(series.tf)
    this.chart.timeScale().applyOptions({ timeVisible: !this.scale.daily, secondsVisible: false })
    this.stopSeries = series.listen({
      onChange: (from) => {
        this.dirtyFrom = Math.min(this.dirtyFrom, from)
        inTurn(this.draw)
      },
      onRebuild: (reason) => {
        this.rebuild = true
        if (reason === 'replace') this.fresh = true
        onFrame(this.draw)
      },
    })
    this.rebuild = true
    this.fresh = true
    this.tick = null
    this.syncLayer()
    onFrame(this.draw)
  }

  setIndicators(lib: Indicators, configs: readonly IndicatorConfig[], split: Record<string, number>): void {
    this.wanted = { lib, configs, split }
    this.syncLayer()
    if (!this.rebuild && this.series) this.layer.rebuild(this.series.bars, true)
    this.read()
  }

  setTick(tick: number | null): void {
    if (this.tick === tick) return
    this.tick = tick
    this.applyTick()
    onFrame(this.draw)
  }

  applyLook(look: Look): void {
    const before = this.look
    this.look = look
    this.scale.zone = look.zone
    const { up, down } = look.colors
    this.volumeUp = withAlpha(up, 0.32)
    this.volumeDown = withAlpha(down, 0.32)
    this.partialUp = withAlpha(up, 0.14)
    this.partialDown = withAlpha(down, 0.14)
    const [rise, fall] = look.type === 'candles' || look.type === 'heikin' || look.type === 'hollow' ? [up, down] : [CLEAR, CLEAR]
    this.candles.applyOptions({
      upColor: rise,
      downColor: fall,
      wickUpColor: rise,
      wickDownColor: fall,
      borderUpColor: rise,
      borderDownColor: fall,
      borderVisible: look.type === 'hollow',
    })
    if (before.type !== look.type) this.changeFace()
    if (look.type === 'bars') this.face?.applyOptions({ upColor: up, downColor: down })
    this.applyMode()
    // Margins keep their place on the screen, so the volume still has its room underneath.
    this.candles.priceScale().applyOptions({
      invertScale: look.flip,
      scaleMargins: { top: 0.12, bottom: look.volume ? 0.2 : 0.08 },
    })
    this.volume.applyOptions({ visible: look.volume })
    const marks: DeepPartial<TimeScaleOptions> = {
      tickMarkFormatter: (t: Time, kind: number) => formatAxisMark(Number(t), kind, this.look.zone, this.scale.daily),
    }
    this.chart.applyOptions({
      layout: { attributionLogo: look.logo, fontSize: look.fontSize },
      localization: { timeFormatter: (t: Time) => formatStamp(Number(t), this.look.zone, this.scale.daily) },
      timeScale: marks,
    })
    if (look.logo) this.tidyLogo()
    if (before.zone !== look.zone || before.colors !== look.colors || before.market !== look.market || before.type !== look.type) {
      // Mark weights and volume colours are stored per point, so the points must be handed over again.
      if (before.zone !== look.zone) this.reweigh()
      this.rebuild = true
      onFrame(this.draw)
    }
    const same = JSON.stringify(before.symbol) === JSON.stringify(look.symbol)
    if (before.colors !== look.colors || before.market !== look.market || before.flip !== look.flip || !same) this.syncLayer()
    if (before.linkCrosshair && !look.linkCrosshair) this.showCrosshair(null)
  }

  private applyMode(): void {
    // Prices of two symbols only fit on one scale as a change since the left edge of the screen.
    const mode = this.rivals.length ? PriceScaleMode.Percentage : this.look.log ? PriceScaleMode.Logarithmic : PriceScaleMode.Normal
    this.candles.priceScale().applyOptions({ mode })
  }

  setRivals(wanted: readonly (Rival & { source: BarSource })[]): void {
    const same = (a: RivalLine, b: Rival & { source: BarSource }) => a.source === b.source && a.color === b.color
    for (const r of this.rivals) if (!wanted.some((w) => same(r, w))) this.dropRival(r)
    this.rivals = wanted.map((w) => this.rivals.find((r) => same(r, w)) ?? this.addRival(w))
    this.applyMode()
    onFrame(this.draw)
  }

  private addRival({ symbol, color, source }: Rival & { source: BarSource }): RivalLine {
    const line = this.chart.addSeries(LineSeries, {
      color,
      lineWidth: 2,
      lastValueVisible: false,
      priceLineVisible: false,
      crosshairMarkerVisible: false,
    })
    const rival: RivalLine = { symbol, color, source, line, tag: null, closes: [], dirtyFrom: -Infinity, drawnLast: -Infinity, reaching: false, stop: () => {} }
    const changed = (from: number) => {
      rival.dirtyFrom = Math.min(rival.dirtyFrom, from)
      inTurn(this.draw)
    }
    rival.stop = source.listen({ onChange: changed, onRebuild: () => changed(-Infinity) })
    return rival
  }

  private dropRival(r: RivalLine): void {
    r.stop()
    this.chart.removeSeries(r.line)
  }

  /** Changed since the left edge of the screen, like the scale, for each symbol that is compared. */
  rivalsAt(index: number): { symbol: string; change: number }[] {
    const range = this.chart.timeScale().getVisibleLogicalRange()
    const left = Math.max(0, Math.floor(range?.from ?? 0))
    return this.rivals.map(({ symbol, closes }) => {
      let i = left
      while (i < closes.length && Number.isNaN(closes[i])) i++
      return { symbol, change: (closes[index] ?? NaN) / (closes[i] ?? NaN) - 1 }
    })
  }

  private drawRival(r: RivalLine, bars: readonly BarTuple[], from: number): void {
    const { source, line } = r
    const first = bars[0]
    const theirs = source.bars[0]
    if (first && theirs && theirs[0] > first[0] && source.older.peek() === 'idle' && !r.reaching) {
      r.reaching = true
      void source.reach(first[0]).finally(() => (r.reaching = false))
    }
    const start = Math.min(from, lowerBound(bars, r.dirtyFrom))
    r.dirtyFrom = Infinity
    if (start >= bars.length && r.closes.length === bars.length) return
    r.closes.length = Math.min(r.closes.length, start)
    for (const close of closesAt(bars, source.bars, start)) r.closes.push(close)
    const point = (i: number): LineData<Time> => ({ time: bars[i]![0] as UTCTimestamp, value: r.closes[i]! })
    const known = (i: number) => !Number.isNaN(r.closes[i]!)
    if (bars.length - start > MAX_STEPS || start === 0) {
      line.setData(bars.flatMap((_, i) => (known(i) ? [point(i)] : [])))
    } else {
      for (let i = start; i < bars.length; i++) if (known(i)) line.update(point(i), bars[i]![0] < r.drawnLast)
    }
    r.drawnLast = bars.at(-1)?.[0] ?? -Infinity
    const last = r.closes.at(-1) ?? NaN
    if (Number.isNaN(last)) return
    if (r.tag) r.tag.applyOptions({ price: last })
    else r.tag = line.createPriceLine({ price: last, color: r.color, lineVisible: false, axisLabelVisible: true, title: '' })
  }

  private get closesOnly(): boolean {
    return this.look.type === 'line' || this.look.type === 'area'
  }

  private changeFace(): void {
    if (this.face) this.chart.removeSeries(this.face)
    this.face = null
    const quiet = { lastValueVisible: false, priceLineVisible: false } as const
    const { type } = this.look
    if (type === 'bars') this.face = this.chart.addSeries(BarSeries, { ...quiet, thinBars: false })
    else if (type === 'line') this.face = this.chart.addSeries(LineSeries, { ...quiet, color: LINE, lineWidth: 2 })
    else if (type === 'area')
      this.face = this.chart.addSeries(AreaSeries, { ...quiet, lineColor: LINE, lineWidth: 2, topColor: withAlpha(LINE, 0.22), bottomColor: withAlpha(LINE, 0.02) })
    // Before the candles, because the indicators and drawings are painted with those.
    this.face?.setSeriesOrder(this.candles.seriesOrder())
    this.applyFormat()
  }

  setAutoScale(on: boolean): void {
    this.candles.priceScale().applyOptions({ autoScale: on })
    this.autoScale.value = on
  }

  toLatest(): void {
    this.chart.timeScale().scrollToRealTime()
    this.setAutoScale(true)
  }

  /** The time of the newest bar, or null before there is one. */
  get newest(): number | null {
    return this.series?.bars.at(-1)?.[0] ?? null
  }

  reach(time: number): Promise<Reach> {
    return this.series?.reach(time) ?? Promise.resolve('failed')
  }

  /** Puts the bar at `time` in the middle and points at it. */
  goTo(time: number): void {
    if (!this.series) return
    // Bars that have just arrived are drawn first, or the view would land somewhere else.
    this.draw()
    const { bars } = this.series
    const i = Math.max(0, Math.min(bars.length - 1, lowerBound(bars, time + 1) - 1))
    const bar = bars[i]
    const range = this.chart.timeScale().getVisibleLogicalRange()
    if (!bar || !range) return
    const half = (range.to - range.from) / 2
    this.chart.timeScale().setVisibleLogicalRange({ from: i - half, to: i + half })
    this.setAutoScale(true)
    // The library moves the view in its next frame, and the crosshair would stay behind.
    requestAnimationFrame(() => requestAnimationFrame(() => this.series?.bars[0] && this.chart.setCrosshairPosition(bar[4], bar[0] as UTCTimestamp, this.candles)))
  }

  scroll(by: number): void {
    const range = this.chart.timeScale().getVisibleLogicalRange()
    if (range) this.chart.timeScale().setVisibleLogicalRange({ from: range.from + by, to: range.to + by })
  }

  /** The newest bar on the screen stays where it is. */
  zoom(factor: number): void {
    const scale = this.chart.timeScale()
    scale.applyOptions({ barSpacing: Math.max(0.8, Math.min(80, scale.options().barSpacing * factor)) })
  }

  picture(title: { name: string; about: string; when: string }): HTMLCanvasElement {
    return drawPicture(this.chart.takeScreenshot(true), this.host, title)
  }

  checkRange(): void {
    this.onRange(this.chart.timeScale().getVisibleLogicalRange())
  }

  retryOlder(): void {
    void this.series?.loadOlder()
  }

  showCrosshair(point: CrosshairPoint | null): void {
    this.pendingPeer = point
    onFrame(this.drawPeer)
  }

  /** The price under a point of the page, or null outside the candles. */
  priceAt(x: number, y: number): number | null {
    const row = this.candles.getPane().getHTMLElement()
    const box = (row?.children[1] ?? this.host).getBoundingClientRect()
    if (x < box.left || x > box.right || y < box.top || y > box.bottom) return null
    return this.priceFrom(y - box.top)
  }

  /** The price at a height of the candle pane, rounded to a tick. */
  private priceFrom(y: number): number | null {
    const price = this.candles.coordinateToPrice(y)
    const tick = this.usedTick || 0.01
    return price === null ? null : Number((Math.round(price / tick) * tick).toPrecision(12))
  }

  priceText(price: number): string {
    return formatPrice(price, this.usedTick || 0.01)
  }

  /** The price under the mouse, if it is over the candles. */
  get aimed(): number | null {
    return this.pointer && this.priceAt(this.pointer.x, this.pointer.y)
  }

  readSoon(): void {
    onFrame(this.readFrame)
  }

  destroy(): void {
    if (this.sharing) shareCrosshair(this, null)
    cancelFrame(this.draw)
    cancelFrame(this.drawPeer)
    cancelFrame(this.readFrame)
    cancelFrame(this.readScale)
    cancelFrame(this.readSplit)
    this.stopSeries()
    for (const r of this.rivals) r.stop()
    this.drawings.destroy()
    this.alerts.destroy()
    this.layer.destroy()
    for (const fn of this.undo) fn()
    this.chart.remove()
  }

  private readonly draw = (): void => {
    if (!this.visible || !this.series) return
    if (this.size) {
      this.chart.resize(this.size.w, this.size.h)
      this.size = null
      // The library keeps the crosshair at its old pixel, which is now another bar and price.
      this.chart.clearCrosshairPosition()
    }
    const bars = this.series.bars
    const changed = this.rebuild ? 0 : lowerBound(bars, this.dirtyFrom)
    if (this.rebuild) this.drawAll(bars)
    else if (this.dirtyFrom !== Infinity) {
      const from = lowerBound(bars, this.dirtyFrom)
      if (bars.length - from > MAX_STEPS) this.drawAll(bars)
      else {
        this.layer.update(bars, from)
        // The end of a bar can still change the colour that an indicator gave it.
        const first = this.layer.paintsCandles ? Math.max(0, from - 1) : from
        if (this.look.type === 'heikin') heikin(bars, this.averages, from)
        for (let i = first; i < bars.length; i++) this.drawOne(bars[i]!, i)
      }
    }
    if (this.recolor) this.paintCandles(bars)
    for (const r of this.rivals) this.drawRival(r, bars, changed)
    this.dirtyFrom = Infinity
    this.drawPrice(bars[bars.length - 1])
    this.read()
  }

  private drawPrice(last: BarTuple | undefined): void {
    if (!last) {
      if (this.priceLine) this.candles.removePriceLine(this.priceLine)
      this.priceLine = null
      return
    }
    const color = last[4] >= last[1] ? this.look.colors.up : this.look.colors.down
    const line = { price: last[4], color }
    if (this.priceLine) this.priceLine.applyOptions(line)
    else {
      this.priceLine = this.candles.createPriceLine({
        ...line,
        lineWidth: 1,
        lineStyle: LineStyle.Dotted,
        axisLabelVisible: true,
        title: '',
      })
    }
  }

  private drawAll(bars: readonly BarTuple[]): void {
    this.applyTick()
    this.paintCandles(bars)
    this.volume.setData(
      bars.map((b) => ({ time: b[0] as UTCTimestamp, value: b[5], color: this.volumeColor(b) })),
    )
    this.drawnLast = bars[bars.length - 1]?.[0] ?? -Infinity
    this.rebuild = false
    this.layer.rebuild(bars)
    if (this.fresh && bars.length > 0) {
      this.fresh = false
      this.resetView(bars.length)
    }
    if (this.keepRange) {
      this.chart.timeScale().setVisibleLogicalRange(this.keepRange)
      this.keepRange = null
    }
    if (this.look.logo) this.tidyLogo()
    // A wide view can still show the start after one page has arrived.
    const range = this.chart.timeScale().getVisibleLogicalRange()
    if (range) this.onRange(range)
  }

  private paintCandles(bars: readonly BarTuple[]): void {
    this.recolor = false
    if (this.look.type === 'heikin') heikin(bars, this.averages)
    const candles = bars.map((b, i) => this.candle(b, i))
    this.candles.setData(this.face ? bars.map((b) => this.plain(b)) : candles)
    this.face?.setData(this.closesOnly ? bars.map((b) => this.close(b)) : candles)
  }

  private plain(b: BarTuple): CandlestickData<Time> {
    return { time: b[0] as UTCTimestamp, open: b[1], high: b[2], low: b[3], close: b[4] }
  }

  private close(b: BarTuple): LineData<Time> {
    return { time: b[0] as UTCTimestamp, value: b[4] }
  }

  private candle(b: BarTuple, i: number): CandlestickData<Time> {
    const color = this.layer.paintsCandles ? this.layer.candleColor(i) : undefined
    const made = this.plain(b)
    const { type, colors } = this.look
    if (type === 'hollow') {
      // Filled when it closed under its open, colored by the close before. With swapped colours a fall
      // is what looks like a rise, so that one is left hollow.
      const edge = color ?? (b[4] >= (this.series?.bars[i - 1]?.[4] ?? b[1]) ? colors.up : colors.down)
      const hollow = colors.swapped ? b[4] <= b[1] : b[4] >= b[1]
      return { ...made, color: hollow ? CLEAR : edge, borderColor: edge, wickColor: edge }
    }
    const a = type === 'heikin' ? this.averages[i] : undefined
    if (a) [made.open, made.high, made.low, made.close] = a
    return color ? { ...made, color, wickColor: color } : made
  }

  private drawOne(b: BarTuple, i: number): void {
    const time = b[0] as UTCTimestamp
    const past = b[0] < this.drawnLast
    const candle = this.candle(b, i)
    this.candles.update(this.face ? this.plain(b) : candle, past)
    this.face?.update(this.closesOnly ? this.close(b) : candle, past)
    this.volume.update({ time, value: b[5], color: this.volumeColor(b) }, past)
    if (!past) this.drawnLast = b[0]
  }

  private volumeColor(b: BarTuple): string {
    const up = b[4] >= b[1]
    if (b[0] >= (this.series?.partialFrom ?? Infinity)) return up ? this.partialUp : this.partialDown
    return up ? this.volumeUp : this.volumeDown
  }

  private resetView(count: number): void {
    const plot = this.chart.timeScale().width()
    const spacing = plot < 420 ? 5 : plot < 900 ? 6.5 : 8
    this.chart.timeScale().applyOptions({ barSpacing: spacing })
    const shown = plot / spacing
    this.chart.timeScale().setVisibleLogicalRange({ from: count - shown + 6, to: count + 5 })
    this.setAutoScale(true)
  }

  private reweigh(): void {
    this.keepRange = this.chart.timeScale().getVisibleLogicalRange()
    this.candles.setData([])
    this.face?.setData([])
    this.volume.setData([])
    for (const r of this.rivals) r.line.setData([])
  }

  private applyTick(): void {
    const bars = this.series?.bars
    const last = bars?.[bars.length - 1]
    const tick = this.tick ?? (last ? guessTick(last[4]) : 0.01)
    if (tick === this.usedTick) return
    this.usedTick = tick
    this.applyFormat()
    this.syncLayer()
  }

  private applyFormat(): void {
    const tick = this.usedTick || 0.01
    const priceFormat = { type: 'custom', minMove: tick, formatter: (p: number) => formatPrice(p, tick) } as const
    this.candles.applyOptions({ priceFormat })
    this.face?.applyOptions({ priceFormat })
  }

  private read(): void {
    const bars = this.series?.bars ?? []
    const last = bars[bars.length - 1] ?? null
    let i = bars.length - 1
    let hovering = false
    if (this.hoverTime !== null) {
      const at = lowerBound(bars, this.hoverTime)
      if (bars[at]?.[0] === this.hoverTime) {
        i = at
        hovering = true
      }
    }
    const axis = this.chart.priceScale('right').width()
    if (axis !== this.axis) {
      this.axis = axis
      this.host.parentElement?.style.setProperty('--axis', `${axis}px`)
    }
    const bar = bars[i] ?? null
    const partial = bar !== null && bar[0] >= this.series!.partialFrom
    const aim = this.aimY === null || !bar ? null : this.priceFrom(this.aimY)
    this.onReading({ bar, previous: bars[i - 1] ?? null, last, hovering, tick: this.usedTick || 0.01, partial, index: i, aim })
  }

  private readonly readFrame = (): void => this.read()

  private readonly onRange = (range: LogicalRange | null): void => {
    const s = this.series
    if (!range || !s || s.bars.length === 0) return
    // Their change counts from the left edge.
    if (this.rivals.length) onFrame(this.readFrame)
    const away = range.to < s.bars.length - 2
    if (away !== this.away.peek()) this.away.value = away
    const atStart = range.from < 0 && s.older.peek() === 'end'
    if (atStart !== this.atStart.peek()) this.atStart.value = atStart
    if (range.from < OLDER_MARGIN && s.older.peek() === 'idle' && !this.fresh) void s.loadOlder()
  }

  private readonly onCrosshair = (event: MouseEventParams<Time>): void => {
    const time = event.time === undefined ? null : Number(event.time)
    if (time !== this.hoverTime) {
      this.hoverTime = time
      onFrame(this.readFrame)
    }
    // Only the candle pane, the first, has prices.
    const aimY = this.finger && event.point && !event.paneIndex ? event.point.y : null
    if (aimY !== this.aimY) {
      this.aimY = aimY
      onFrame(this.readFrame)
    }
    // Moves caused by a linked chart carry no source event; passing them on would echo forever.
    if (!this.look.linkCrosshair || !this.series) return
    if (event.sourceEvent && event.point && time !== null) {
      // Inside an indicator pane the height means something else, so only the time is shared.
      const price = event.paneIndex ? null : this.candles.coordinateToPrice(event.point.y)
      if (price === null && !event.paneIndex) return
      this.sharing = true
      shareCrosshair(this, { time, price, symbol: plainId(this.series.symbol) })
    } else if (this.sharing && !event.point) {
      this.sharing = false
      shareCrosshair(this, null)
    }
  }

  private readonly drawPeer = (): void => {
    const point = this.pendingPeer
    this.pendingPeer = undefined
    if (point === undefined || !this.series) return
    const bars = this.series.bars
    const i = point ? lowerBound(bars, point.time + 1) - 1 : -1
    const bar = bars[i]
    if (!point || !bar || !this.visible || !this.look.linkCrosshair) {
      this.chart.clearCrosshairPosition()
      this.hoverTime = null
      this.read()
      return
    }
    const price = point.symbol === plainId(this.series.symbol) && point.price !== null ? point.price : bar[4]
    this.chart.setCrosshairPosition(price, bar[0] as UTCTimestamp, this.candles)
  }

  private readonly readSplit = (): void => {
    const split = this.layer.dragged()
    if (split) this.onSplit(split)
  }

  private syncLayer(): void {
    if (!this.wanted || !this.series) return
    const { lib, configs, split } = this.wanted
    const tf = tfSeconds(this.series.tf)
    const tick = this.usedTick || 0.01
    const priceFormat = { type: 'custom', minMove: tick, formatter: (p: number) => formatPrice(p, tick) } as const
    const symbol = { ...this.look.symbol, tick }
    this.layer.configure(lib, configs, tf, this.look.market, { ...this.look.colors, priceFormat, symbol, flip: this.look.flip }, split)
    const need = Math.max(0, ...configs.map((c) => (lib.find(c.kind) ? barsNeeded(lib.find(c.kind)!, c, tf) : 0)))
    this.series.ensure(need)
  }

  private readonly readScale = (): void => {
    const on = this.candles.priceScale().options().autoScale
    if (on !== this.autoScale.peek()) this.autoScale.value = on
  }

  // The logo and its link to tradingview.com are required by the licence. The library also puts this
  // site's address in the link, which would reveal a private host name.
  private tidyLogo(): void {
    const link = this.host.querySelector<HTMLAnchorElement>('#tv-attr-logo')
    if (!link) return
    link.href = 'https://www.tradingview.com/'
    link.rel = 'noopener noreferrer'
  }
}
