import { useComputed, useSignal, type ReadonlySignal, type Signal } from '@preact/signals'
import type { ComponentChildren } from 'preact'
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { countsTicks, feedId, hoursOf, infoOf, noticeOf, plainId, pool, providerName, providerOf, providers, quoteOf, refreshHours, renewInfo, sessionsOf } from '../data/market'
import { daySignal } from '../data/recent'
import { Cut } from '../data/replay'
import type { BarSource } from '../data/series'
import { formatCountdown, formatPercent, formatPrice, formatStamp, formatVolume, guessTick, symbolParts } from '../lib/format'
import { everySecond } from '../lib/frame'
import { barClock } from '../lib/sessions'
import { tfName, TIMEFRAMES, type Timeframe } from '../lib/timeframe'
import { gridCount, type ChartConfig } from '../lib/workspace'
import {
  activeChart,
  layout,
  maximised,
  prefs,
  selectChart,
  shownCharts,
  stepChart,
  updateChart,
} from '../state/app'
import { indicators, loadIndicators } from '../indicators/engine'
import { IndicatorRows, showIndicatorValues } from '../indicators/Rows'
import { activeLayer, addAim, addLayer, drawingsOf, magnet, tool } from '../state/drawings'
import { chartAnchor, fullScreen, isPhone, openMenu, openSearch, openSettings, overlay, pointAnchor, roomy, showToast, screen } from '../state/ui'
import { DrawRow, ToolHint } from '../draw/ui/DrawBar'
import { DrawStrip, type Bell } from '../draw/ui/DrawStrip'
import { Line } from '../draw/ui/Glyph'
import { alerts, moveAlert } from '../state/alerts'
import { addController } from '../state/charts'
import { picking, replayedUntil, replaying, startReplay } from '../state/replay'
import { needScripts } from '../state/scripts'
import { GridThumb } from '../ui/GridPicker'
import { Glyph, Icon } from '../ui/Icon'
import { canAlert } from '../alerts/draft'
import type { Drawing, DrawingLayer } from '../draw/index'
import { TypeGlyph } from './ChartMenu'
import { chartColors } from './colors'
import { ChartController, type Look, type Reading } from './controller'
import { ReplayBar } from './ReplayBar'
import { TYPE_NAMES } from './types'

const put = (el: HTMLElement | null, text: string): void => {
  if (el && el.textContent !== text) el.textContent = text
}

export function ChartPane({ config, hidden, slot }: { config: ChartConfig; hidden: boolean; slot: number }) {
  const { id, symbol, tf, type, log, flip, volume } = config
  const feed = feedId(symbol, config.ext)
  const market = hoursOf(symbol)
  const sessions = sessionsOf(symbol, config.ext)
  const phone = isPhone.value
  // A phone layout wide enough to hold the tools in its top row: nothing is left for a row below the chart.
  const wide = phone && roomy.value
  const active = activeChart.value.id === id
  const full = maximised.value === id
  const grid = layout.value.grid
  const linkCrosshair = layout.value.link.crosshair && !phone
  const logo = phone || full || gridCount(grid) < 4 || slot === gridCount(grid) - 1
  const colors = chartColors(prefs.value, config)
  const inverted = colors.swapped === true
  const zone = prefs.value.zone
  const fontSize = phone ? 12 : 13

  const host = useRef<HTMLDivElement>(null)
  const price = useRef<HTMLSpanElement>(null)
  const count = useRef<HTMLSpanElement>(null)
  const wick = useRef<HTMLElement>(null)
  const legend = useRef<HTMLDivElement>(null)
  const rows = useRef<HTMLDivElement>(null)
  const lib = indicators.value
  // Quotes follow regular hours; a chart with extended hours compares its own newest price.
  const newest = useSignal<number | null>(null)
  const aim = useSignal<number | null>(null)
  const [ctl, setCtl] = useState<ChartController | null>(null)
  const [series, setSeries] = useState<BarSource | null>(null)
  const past = replaying.value
  /** The phone's list of drawing tools is open. */
  const drawing = useSignal(false)
  // The phone shows the buttons for what the finger is doing in the place of its usual ones, so the chart never moves.
  const acting = phone && ctl !== null && (picking.value || past || ctl.drawings.tool.value !== null || ctl.drawings.selected.value !== null || drawing.value)

  const info = infoOf(symbol).value
  const { base, quote } = symbolParts(symbol, info ?? undefined)
  const label = quote ? `${base}/${quote}` : base
  /** Upright phone: the timeframes get a row of their own and the tools float over the chart. */
  const upright = phone && !wide
  const bare = phone && fullScreen.value
  // In full screen there is no header to hold those buttons, so they float over the chart as when upright.
  const swapped = wide && acting && !bare
  const about = {
    ticker: base + quote,
    exchange: providerName(providerOf(symbol)),
    kind: info?.kind ?? 'crypto',
    name: info?.name ?? label,
    currency: info?.quote ?? quote,
    base: info?.base ?? base,
  }
  const look: Look = { colors, type, zone, log, flip, logo, fontSize, linkCrosshair, volume, market, symbol: about }

  useLayoutEffect(() => {
    const c = new ChartController(host.current!, look, {
      tool,
      magnet,
      say: (text, undo) => showToast(text, undo && { label: 'Undo', run: undo }),
    })
    const forget = addLayer(id, c.drawings)
    const forgetAim = addAim(id, () => c.aimed)
    const forgetController = addController(id, c)
    c.onPress = (time) => picking.peek() && startReplay(time)
    c.onReading = (r) => {
      showReading(r, legend.current, price.current)
      newest.value = r.last?.[4] ?? null
      aim.value = r.aim
      showIndicatorValues(rows.current, c, r)
    }
    c.onSplit = (split) => updateChart(id, { split })
    setCtl(c)
    return () => {
      forget()
      forgetAim()
      forgetController()
      c.destroy()
    }
  }, [])

  useEffect(() => {
    if (!ctl) return
    put(price.current, '')
    const s = pool.acquire(feed, tf)
    const cut = past ? new Cut(s, replayedUntil) : null
    ctl.setSeries(cut ?? s)
    setSeries(cut ?? s)
    return () => {
      cut?.close()
      pool.release(s)
    }
  }, [ctl, feed, tf, past])

  useEffect(() => renewInfo(symbol), [symbol])
  useEffect(() => ctl?.drawings.setStore(drawingsOf(symbol)), [ctl, symbol])
  useEffect(() => ctl?.setTick(info?.tick ?? null), [ctl, feed, tf, info?.tick])
  useEffect(() => ctl?.applyLook(look), [ctl, colors, type, zone, log, flip, logo, fontSize, linkCrosshair, volume, market, about.ticker, about.name])

  const waiting = useComputed(() =>
    alerts.value.flatMap(({ id, symbol: of, status, condition: { left, right } }) =>
      status === 'active' && plainId(of) === symbol && left.type === 'price' && right.type === 'level' ? [{ id, price: right.value }] : [],
    ),
  )
  useEffect(() => {
    if (!ctl) return
    ctl.alerts.onMove = (alert, price) => void moveAlert(alert, price)
    ctl.alerts.onOpen = (alert) => {
      overlay.value = { kind: 'alert', id: alert }
    }
    return waiting.subscribe((levels) => ctl.alerts.set(levels))
  }, [ctl, symbol])

  const rivals = config.compare.filter((r) => r.symbol !== symbol)
  useEffect(() => {
    if (!ctl) return
    const held = rivals.map((r) => ({ ...r, source: pool.acquire(r.symbol, tf) }))
    ctl.setRivals(held)
    return () => held.forEach((h) => pool.release(h.source))
  }, [ctl, tf, JSON.stringify(rivals)])

  const some = config.indicators.length > 0
  useEffect(() => {
    if (some) void loadIndicators()
  }, [some])
  useEffect(() => needScripts(config.indicators.map((i) => i.kind)), [config.indicators])
  useEffect(() => {
    if (ctl && lib) ctl.setIndicators(lib, config.indicators, config.split)
  }, [ctl, lib, config.indicators, config.split])

  useEffect(
    () =>
      everySecond((nowMs) => {
        const el = count.current
        if (!el) return
        refreshHours()
        const now = nowMs / 1000
        const clock = sessions === undefined ? null : barClock(now, tf, sessions)
        let left = 0
        if (!clock) put(el, '')
        else if ('end' in clock) {
          left = (clock.end - now) / clock.size
          put(el, formatCountdown(Math.ceil(clock.end - now)))
        } else put(el, 'Closed')
        const opens = clock && 'opens' in clock ? clock.opens : null
        const title = opens ? `The market opens ${formatStamp(opens, zone, false)}` : 'Time until this bar closes'
        if (el.title !== title) el.title = title
        if (wick.current) wick.current.style.transform = `scaleX(${left.toFixed(4)})`
      }),
    [tf, sessions, zone],
  )
  const pickTimeframe = (anchor: Element) =>
    openMenu(
      anchor,
      'Timeframe',
      TIMEFRAMES.map((t) => ({ label: t, hint: tfName(t), selected: t === tf, run: () => updateChart(id, { tf: t }) })),
      phone,
    )

  return (
    <section
      class="pane"
      data-active={active}
      data-chart={id}
      data-swapped={inverted}
      hidden={hidden}
      aria-label={`${label}, ${tfName(tf)}`}
      onPointerDownCapture={() => selectChart(id)}
      onFocusCapture={() => selectChart(id)}
    >
      <PaneHeader
        acting={swapped}
        fill={
          !phone && gridCount(grid) > 1
            ? () => {
                maximised.value = full ? null : id
              }
            : undefined
        }
      >
        <button type="button" class="symbol" onClick={() => openSearch('chart')} title="Change symbol">
          <b>
            <span>{label}</span>
            {phone && <Glyph shape="chevron" />}
          </b>
          <small>
            {providerName(providerOf(symbol))}
            {upright && !past && <span ref={count} class="countdown" />}
          </small>
        </button>
        {upright && !past && <DayRange symbol={symbol} />}
        {wide && (
          <button type="button" class="tf-pick" title="Change timeframe" aria-label={`${tfName(tf)}. Change timeframe`} onClick={(e) => pickTimeframe(e.currentTarget)}>
            <b>
              {tf}
              <Glyph shape="chevron" />
            </b>
            {!past && <small ref={count} class="countdown" />}
          </button>
        )}
        {/* The buttons for what the finger is doing stand where the tools stood: the symbol and the timeframe stay in reach. */}
        {wide && (swapped ? <PhoneActing ctl={ctl!} drawing={drawing} /> : <PhoneTools config={config} draw={() => (drawing.value = true)} />)}
        <div class="now">
          <span ref={price} class="price" />
          {!past && <Change key={feed} symbol={symbol} {...(feed === symbol ? {} : { last: newest })} />}
        </div>
        {!phone && (
          <>
            <div class="chips" role="radiogroup" aria-label="Timeframe">
              <TimeframeChips tf={tf} pick={(t) => updateChart(id, { tf: t })} />
            </div>
            <button type="button" class="tf-button" title="Change timeframe" onClick={(e) => pickTimeframe(e.currentTarget)}>
              {tf}
              <Glyph shape="chevron" />
            </button>
            <button
              type="button"
              class="pane-button"
              title={`Chart type and more (${TYPE_NAMES[type]})`}
              aria-label="Chart type and more"
              onClick={(e) => {
                selectChart(id)
                chartAnchor.value = { chart: id, anchor: e.currentTarget }
              }}
            >
              <TypeGlyph type={type} />
            </button>
            <button
              type="button"
              class="pane-button"
              title="Indicators ( / )"
              aria-label="Indicators"
              onClick={() => {
                selectChart(id)
                overlay.value = { kind: 'indicators' }
              }}
            >
              <Icon name="bar-chart" size={18} />
              <span>Indicators</span>
            </button>
            <button
              type="button"
              class="pane-button"
              title="New alert (Alt+A)"
              aria-label="New alert"
              onClick={() => {
                selectChart(id)
                overlay.value = { kind: 'alert', id: null }
              }}
            >
              <Icon name="bell" size={18} />
              <span>Alert</span>
            </button>
            {!past && <span ref={count} class="countdown" />}
          </>
        )}
        {phone ? (
          <Pager />
        ) : (
          gridCount(grid) > 1 && (
            <button
              type="button"
              class="square"
              title={full ? 'Back to the grid (Esc)' : 'Maximise (or double-click the top bar)'}
              aria-label={full ? 'Back to the grid' : 'Maximise'}
              onClick={() => {
                maximised.value = full ? null : id
              }}
            >
              <Glyph shape={full ? 'shrink' : 'expand'} />
            </button>
          )
        )}
      </PaneHeader>
      {upright && <TimeframeRow tf={tf} pick={(t) => updateChart(id, { tf: t })} more={pickTimeframe} />}
      <div class="wick" aria-hidden="true" data-past={past}>
        {!past && <i ref={wick} />}
      </div>
      <div class="plot" style={inverted ? { '--up': colors.up, '--down': colors.down } : {}}>
        <div
          ref={host}
          class="canvas"
          onContextMenu={(e) => {
            const price = phone ? null : (ctl?.priceAt(e.clientX, e.clientY) ?? null)
            if (!ctl || price === null) return
            e.preventDefault()
            chartMenu(e, ctl, price)
          }}
        />
        <div ref={legend} class="legend">
          {flip && <em>Flipped</em>}
          <span>
            O <b />
          </span>
          <span>
            H <b />
          </span>
          <span>
            L <b />
          </span>
          <span>
            C <b />
          </span>
          <span class="legend-change">
            <b />
          </span>
          <span class="legend-volume">
            {countsTicks(symbol) ? 'Ticks' : 'Vol'} <b />
            <i> partial</i>
          </span>
        </div>
        {ctl && ((lib && some) || rivals.length > 0) && <IndicatorRows config={config} rivals={rivals} ctl={ctl} lib={lib} root={rows} series={series} dense={!phone && !full && gridCount(grid) >= 9} />}
        {!phone && ctl && <Editing layer={ctl.drawings} />}
        {series && ctl && <Overlays series={series} ctl={ctl} config={config} label={label} phone={phone} logo={logo} aim={aim} />}
        {(upright || bare) && ctl && acting && (
          <div class="phone-bar acting">
            <PhoneActing ctl={ctl} drawing={drawing} />
          </div>
        )}
        {upright && ctl && !acting && !bare && (
          <div class="phone-bar">
            <PhoneTools config={config} draw={() => (drawing.value = true)} />
          </div>
        )}
        {bare && !acting && (
          <button type="button" class="leave-full" title="Show everything again" aria-label="Leave full screen" onClick={() => (fullScreen.value = false)}>
            {label} · {tf}
            <Glyph shape="shrink" />
          </button>
        )}
      </div>
    </section>
  )
}

/** A line can carry an alert. Read it while rendering, so that the bell follows the list. */
function bellFor(d: Drawing): Bell | null {
  if (!canAlert(d)) return null
  const known = alerts.value.find((a) => a.condition.right.type === 'drawing' && a.condition.right.id === d.id)
  return {
    set: known?.status === 'active',
    open: () => {
      overlay.value = known ? { kind: 'alert', id: known.id } : { kind: 'alert', id: null, line: d.id }
    },
  }
}

/** Over the chart: the next step of a tool, or the buttons of the selected drawing. */
function Editing({ layer }: { layer: DrawingLayer }) {
  const kind = layer.tool.value
  const d = layer.selected.value
  if (kind) return activeLayer.value === layer ? <ToolHint layer={layer} kind={kind} float /> : null
  return d && <DrawStrip layer={layer} d={d} float bell={bellFor(d)} />
}

/** Right click: what can start at this price. */
function chartMenu(e: MouseEvent, ctl: ChartController, price: number): void {
  const text = ctl.priceText(price)
  openMenu(pointAnchor(e.clientX, e.clientY), 'Chart', [
    { label: `Alert at ${text}`, hint: 'Alt+A', run: () => (overlay.value = { kind: 'alert', id: null, price }) },
    { label: `Horizontal line at ${text}`, run: () => ctl.drawings.addLevel(price) },
  ])
}

/** The buttons for what the finger is doing: a replay, a tool being placed, a selected drawing, or the list of tools. */
function PhoneActing({ ctl, drawing }: { ctl: ChartController; drawing: Signal<boolean> }) {
  const layer = ctl.drawings
  const kind = layer.tool.value
  const d = layer.selected.value
  if (picking.value || replaying.value) return <ReplayBar />
  if (kind) return <ToolHint layer={layer} kind={kind} />
  if (d) return <DrawStrip layer={layer} d={d} bell={bellFor(d)} />
  return <DrawRow layer={layer} close={() => (drawing.value = false)} />
}

/** What a chart can be given on a phone: in the top row where that has room, below the chart where it has none. */
function PhoneTools({ config, draw }: { config: ChartConfig; draw: () => void }) {
  return (
    <>
      <button
        type="button"
        class="tool"
        title="Indicators"
        aria-label="Indicators"
        onClick={() => {
          overlay.value = { kind: 'indicators' }
        }}
      >
        <Icon name="bar-chart" />
        <span>Indicators</span>
      </button>
      <button type="button" class="tool" title="Drawing tools" aria-label="Draw" onClick={draw}>
        <Icon name="pencil" />
        <span>Draw</span>
      </button>
      <button
        type="button"
        class="tool"
        title="New alert"
        aria-label="New alert"
        onClick={() => {
          overlay.value = { kind: 'alert', id: null }
        }}
      >
        <Icon name="bell" />
        <span>Alert</span>
      </button>
      <button
        type="button"
        class="tool flip"
        title="Turn the chart upside down"
        aria-label="Flip chart"
        aria-pressed={config.flip}
        onClick={() => updateChart(config.id, { flip: !config.flip })}
      >
        <Icon name="up-down-arrow" />
        <span>Flip</span>
      </button>
      <span class="spacer" />
      <button type="button" class="tool full-screen" title="Full screen" aria-label="Full screen" onClick={() => (fullScreen.value = true)}>
        <Glyph shape="expand" />
        <span>Full screen</span>
      </button>
      <button
        type="button"
        class="tool more"
        title={`Chart type and more (${TYPE_NAMES[config.type]})`}
        aria-label="Chart type and more"
        onClick={(e) => {
          chartAnchor.value = { chart: config.id, anchor: e.currentTarget }
        }}
      >
        <TypeGlyph type={config.type} />
        <Glyph shape="chevron" />
      </button>
    </>
  )
}

/** A finger has left the crosshair on a price: what a right click offers a mouse. */
function AimButtons({ ctl, aim }: { ctl: ChartController; aim: ReadonlySignal<number | null> }) {
  const at = (run: (price: number) => void) => () => {
    const price = aim.peek()
    if (price !== null) run(price)
  }
  return (
    <>
      <button type="button" class="tool aim" onClick={at((price) => (overlay.value = { kind: 'alert', id: null, price }))}>
        <Icon name="bell" size={16} />
        Alert here
      </button>
      <button type="button" class="tool aim" onClick={at((price) => ctl.drawings.addLevel(price))}>
        <Line name="hline" />
        Line here
      </button>
    </>
  )
}

/** Dragging the price scale switches this off, and that is the only moment to offer it. */
function AutoButton({ ctl }: { ctl: ChartController }) {
  return (
    <button type="button" class="tool" title="Fit prices to the screen automatically" onClick={() => ctl.setAutoScale(true)}>
      Auto
    </button>
  )
}

function PaneHeader({ children, acting, fill }: { children: ComponentChildren; acting: boolean; fill: (() => void) | undefined }) {
  const start = useRef<{ x: number; y: number } | null>(null)
  const swiped = useRef(false)
  return (
    <header
      class={acting ? 'pane-header acting' : 'pane-header'}
      // Twice on the bar itself, not on one of its buttons.
      onDblClick={(e) => {
        if (fill && !(e.target as Element).closest('button')) fill()
      }}
      onPointerDown={(e) => {
        swiped.current = false
        // A swipe changes the chart, but not from under the buttons of a drawing.
        start.current = isPhone.peek() && !acting ? { x: e.clientX, y: e.clientY } : null
      }}
      onPointerUp={(e) => {
        const from = start.current
        start.current = null
        if (!from) return
        const dx = e.clientX - from.x
        if (Math.abs(dx) < 48 || Math.abs(dx) < 2 * Math.abs(e.clientY - from.y)) return
        swiped.current = true
        stepChart(dx < 0 ? 1 : -1)
      }}
      onClickCapture={(e) => {
        if (!swiped.current) return
        swiped.current = false
        e.stopPropagation()
        e.preventDefault()
      }}
    >
      {children}
    </header>
  )
}

function TimeframeChips({ tf, pick }: { tf: string; pick: (t: (typeof TIMEFRAMES)[number]) => void }) {
  return (
    <>
      {TIMEFRAMES.map((t) => (
        <button
          type="button"
          role="radio"
          key={t}
          aria-checked={t === tf}
          aria-label={tfName(t)}
          class={t === tf ? 'chip on' : 'chip'}
          onClick={() => pick(t)}
        >
          {t}
        </button>
      ))}
    </>
  )
}

/** The timeframes a thumb reaches in one press. The others are behind the last button. */
const QUICK: readonly Timeframe[] = ['1m', '5m', '15m', '1h', '4h', '1D']

function TimeframeRow({ tf, pick, more }: { tf: Timeframe; pick: (t: Timeframe) => void; more: (anchor: HTMLElement) => void }) {
  const other = !QUICK.includes(tf)
  return (
    <div class="tf-row">
      <div role="radiogroup" aria-label="Timeframe">
        {QUICK.map((t) => (
          <button type="button" role="radio" key={t} aria-checked={t === tf} aria-label={tfName(t)} onClick={() => pick(t)}>
            {t}
          </button>
        ))}
      </div>
      <button
        type="button"
        class="tf-more"
        data-on={other}
        title="All timeframes"
        aria-label={other ? `${tfName(tf)}. All timeframes` : 'All timeframes'}
        onClick={(e) => more(e.currentTarget)}
      >
        {other ? tf : <Glyph shape="chevron" />}
      </button>
    </div>
  )
}

/** The highest and lowest price of the last day, or of the last session for a market that closes. */
function DayRange({ symbol }: { symbol: string }) {
  // The phone keeps the chart mounted behind its other screens, where there is nothing to ask for.
  if (screen.value !== 'chart') return null
  const day = daySignal(symbol).value
  const last = quoteOf(symbol).value?.last
  if (!day) return null
  const high = Math.max(day.high, last ?? day.high)
  const low = Math.min(day.low, last ?? day.low)
  const tick = infoOf(symbol).value?.tick ?? guessTick(high)
  return (
    <div class="day-range" title="Highest and lowest of the last 24 hours">
      <span>H {formatPrice(high, tick)}</span>
      <span>L {formatPrice(low, tick)}</span>
    </div>
  )
}

/** A small map of the grid: shows which chart this is, and opens the list of all of them. */
function Pager() {
  const charts = shownCharts.value
  if (charts.length < 2) return null
  const at = charts.indexOf(activeChart.value)
  return (
    <button
      type="button"
      class="pager"
      aria-label={`Chart ${at + 1} of ${charts.length}. Choose a chart`}
      onClick={(e) =>
        openMenu(
          e.currentTarget,
          'Charts in this layout',
          charts.map((c) => {
            const p = symbolParts(c.symbol, infoOf(c.symbol).peek() ?? undefined)
            return {
              label: p.quote ? `${p.base}/${p.quote}` : p.base,
              hint: c.tf,
              selected: c === activeChart.peek(),
              run: () => selectChart(c.id),
            }
          }),
        )
      }
    >
      <GridThumb grid={layout.value.grid} at={at} />
      <small>
        {at + 1}/{charts.length}
      </small>
    </button>
  )
}

export function Change({ symbol, last }: { symbol: string; last?: ReadonlySignal<number | null> }) {
  const q = quoteOf(symbol)
  const ratio = useComputed(() => {
    const v = q.value
    return v?.open24h ? (last?.value ?? v.last) / v.open24h - 1 : NaN
  })
  const text = useComputed(() => (Number.isNaN(ratio.value) ? '' : formatPercent(ratio.value)))
  const tone = useComputed(() => {
    const r = ratio.value
    // Not known yet is neither up nor down, or an empty badge turns green.
    return `change ${Number.isNaN(r) || Math.abs(r) < 0.00005 ? '' : r < 0 ? 'down' : 'up'}`
  })
  return (
    <span class={tone} title={hoursOf(symbol) === 'always' ? 'Change over 24 hours' : 'Change since the previous close'}>
      {text}
    </span>
  )
}

/** "ETH/USD", and where it trades when that is another exchange than `from`. */
function marketName(symbol: string, from: string): string {
  const { base, quote } = symbolParts(symbol, infoOf(symbol).value ?? undefined)
  const pair = quote ? `${base}/${quote}` : base
  return providerOf(symbol) === providerOf(from) ? pair : `${pair} on ${providerName(providerOf(symbol))}`
}

function showReading(r: Reading, legend: HTMLElement | null, price: HTMLElement | null): void {
  if (!r.last || !r.bar) {
    legend?.classList.remove('filled')
    return
  }
  put(price, formatPrice(r.last[4], r.tick))
  if (!legend) return
  legend.classList.add('filled')
  legend.toggleAttribute('data-hover', r.hovering)
  const [, o, h, l, c, v] = r.bar
  const change = r.previous ? c / r.previous[4] - 1 : c / o - 1
  const cells = legend.querySelectorAll('b')
  ;[o, h, l, c].forEach((n, i) => put(cells[i]!, formatPrice(n, r.tick)))
  put(cells[4]!, formatPercent(change))
  put(cells[5]!, formatVolume(v))
  const tone = Math.abs(change) < 0.00005 ? 'flat' : change > 0 ? 'up' : 'down'
  if (legend.dataset['tone'] !== tone) legend.dataset['tone'] = tone
  legend.classList.toggle('partial', r.partial)
}

function ScaleButtons({ ctl, config }: { ctl: ChartController; config: ChartConfig }) {
  return (
    <>
      {hoursOf(config.symbol) === 'us_stocks' && (
        <button
          type="button"
          class="tool scale"
          data-tells
          aria-pressed={config.ext}
          title="Trading before and after regular hours"
          onClick={() => updateChart(config.id, { ext: !config.ext })}
        >
          Ext
        </button>
      )}
      {config.compare.length === 0 && (
        <button
          type="button"
          class="tool scale"
          data-tells
          aria-pressed={config.log}
          title="Logarithmic price scale"
          onClick={() => updateChart(config.id, { log: !config.log })}
        >
          Log
        </button>
      )}
      <button
        type="button"
        class="tool scale"
        aria-pressed={config.flip}
        title="Turn the chart upside down (Alt+I)"
        onClick={() => updateChart(config.id, { flip: !config.flip })}
      >
        Flip
      </button>
      <button
        type="button"
        class="tool scale"
        aria-pressed={ctl.autoScale.value}
        title="Fit prices to the screen automatically"
        onClick={() => ctl.setAutoScale(!ctl.autoScale.value)}
      >
        Auto
      </button>
    </>
  )
}

function Overlays({
  series,
  ctl,
  config,
  label,
  phone,
  logo,
  aim,
}: {
  series: BarSource
  ctl: ChartController
  config: ChartConfig
  label: string
  phone: boolean
  logo: boolean
  aim: ReadonlySignal<number | null>
}) {
  const [slow, setSlow] = useState(false)
  // Whether there is a price at all, so that a moving finger does not redraw this.
  const armed = useComputed(() => aim.value !== null)
  const state = series.state.value
  const older = series.older.value
  const away = ctl.away.value
  const source = providers.value.find((p) => p.id === providerOf(config.symbol))
  const notice = noticeOf(series.symbol).value
  const busier = replaying.value ? undefined : infoOf(config.symbol).value?.busier
  // The library's logo stands at the bottom left of the last pane. Without indicators below, that is this one.
  const besideLogo = logo && ctl.layer.panes.value.length < 2

  useEffect(() => {
    setSlow(false)
    const t = setTimeout(() => setSlow(true), 350)
    return () => clearTimeout(t)
  }, [series])
  // Reaching the end of history does not move the view, so the note has to be worked out again.
  useEffect(() => {
    if (older === 'end') ctl.checkRange()
  }, [older, ctl])

  if (state === 'error') {
    return (
      <div class="cover" role="alert">
        <Icon name="warning" size={24} />
        <p>
          <b>{label} did not load.</b>
          {series.error}
        </p>
        <div class="cover-actions">
          {series.needsKeys ? (
            <button type="button" class="button" onClick={() => openSettings('sources')}>
              Open Settings
            </button>
          ) : (
            <button type="button" class="button" onClick={() => void series.refresh()}>
              Try again
            </button>
          )}
          <button type="button" class="button quiet" onClick={() => openSearch('chart')}>
            Pick another symbol
          </button>
        </div>
      </div>
    )
  }
  if (state === 'loading') return slow ? <div class="cover hush">Loading {label}</div> : null
  if (series.bars.length === 0) {
    return (
      <div class="cover">
        <p>
          <b>
            No {tfName(config.tf)} bars for {label}.
          </b>
          Try another timeframe or symbol.
        </p>
      </div>
    )
  }
  return (
    <>
      <div class="notes">
        {source?.status === 'down' && (
          <span class="note bad">
            <Icon name="warning" size={16} />
            {source.message ?? `${source.name} is offline. Reconnecting.`}
          </span>
        )}
        {notice && <span class="note">{notice}</span>}
        {older === 'loading' && <span class="note">Loading older bars</span>}
        {older === 'error' && (
          <button type="button" class="note press" onClick={() => ctl.retryOlder()}>
            Older bars did not load. Try again
          </button>
        )}
        {ctl.atStart.value && <span class="note">Start of the available history</span>}
      </div>
      <div class="tools">
        {busier && (
          <button type="button" class="note press hint" data-logo={besideLogo} onClick={() => updateChart(config.id, { symbol: busier })}>
            Few trades here. Switch to {marketName(busier, config.symbol)}
          </button>
        )}
        {away && (
          <button type="button" class="tool" title="Jump to the latest bar" onClick={() => ctl.toLatest()}>
            <Icon name="fast-forward-button" size={16} />
            Latest
          </button>
        )}
        {phone ? !ctl.autoScale.value && <AutoButton ctl={ctl} /> : <ScaleButtons ctl={ctl} config={config} />}
        {phone && armed.value && !replaying.value && !picking.value && !ctl.drawings.tool.value && !ctl.drawings.selected.value && (
          <AimButtons ctl={ctl} aim={aim} />
        )}
      </div>
    </>
  )
}
