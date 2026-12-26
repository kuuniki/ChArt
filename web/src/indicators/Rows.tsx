import type { RefObject } from 'preact'
import { useLayoutEffect, useState } from 'preact/hooks'
import type { ChartController, Reading } from '../chart/controller'
import { formatPercent, formatPrice, formatVolume, symbolParts } from '../lib/format'
import type { Rival } from '../chart/rivals'
import { countsTicks, infoOf, pool } from '../data/market'
import type { BarSource } from '../data/series'
import type { ChartConfig } from '../lib/workspace'
import { changeIndicator, layout, removeIndicator, removeRival, selectChart, updateChart } from '../state/app'
import { isScript, nameOf, REMOVED, scripts, troubles } from '../state/scripts'
import { isPhone, legendOpen, openMenu, overlay, setLegendOpen, shortScreen } from '../state/ui'
import { Glyph, Icon } from '../ui/Icon'
import { labelOf, type IndicatorConfig } from './config'
import type { Indicators } from './engine'
import { readable } from './ink'
import { statuses } from './status'
import type { Meta } from './types'

export const formatValue = (value: number, meta: Meta, tick: number): string =>
  meta.format === 'price' ? formatPrice(value, tick) : meta.format === 'volume' ? formatVolume(value) : plain(value)

/** Two decimals, or as many as it takes to see anything of a small number. */
const plain = (value: number): string => {
  const size = Math.abs(value)
  return size > 0 && size < 0.1 ? value.toFixed(Math.min(8, 1 - Math.floor(Math.log10(size)) + 1)) : value.toFixed(2)
}

/** Lines of a script that get a number behind its name. More would run off the chart. */
const MOST_VALUES = 6

/** Height of one line of names. */
const ROW = 20

/** Names, current values and buttons of a chart's indicators, over the pane each one is drawn in. */
export function IndicatorRows({
  config,
  rivals,
  ctl,
  lib,
  root,
  dense,
  series,
}: {
  config: ChartConfig
  rivals: readonly Rival[]
  ctl: ChartController
  /** Null until the first indicator is wanted. */
  lib: Indicators | null
  root: RefObject<HTMLDivElement | null>
  /** Many small charts: names only, side by side. */
  dense: boolean
  series: BarSource | null
}) {
  const boxes = ctl.layer.panes.value
  const volume = countsTicks(config.symbol) ? 'ticks' : series?.partial.value ? 'partial' : ''
  const known = config.indicators.flatMap((c) => {
    const meta = lib?.find(c.kind) ?? null
    if (!lib) return []
    return meta || isScript(c.kind) ? [{ c, meta, box: boxes.find((b) => b.id === c.id) }] : []
  })
  const main = known.filter((k) => !k.box)
  // A phone keeps the chart clean: the names fold into one button until asked for.
  const tucked = isPhone.value && !dense && !legendOpen.value
  // The names start right under the line of prices. On a narrow phone that line takes two.
  const [top, setTop] = useState(isPhone.value && !shortScreen.value ? 44 : 25)
  useLayoutEffect(() => {
    const legend = root.current?.parentElement?.querySelector<HTMLElement>('.legend')
    if (!legend) return
    const read = () => setTop(legend.offsetTop + legend.offsetHeight + 2)
    read()
    const watch = new ResizeObserver(read)
    watch.observe(legend)
    return () => watch.disconnect()
  }, [root])
  // The names stay inside the candle pane, whatever its height.
  const candles = boxes[0]?.height ?? Infinity
  const room = Math.max(1, Math.floor((candles - top - 4) / ROW) - rivals.length)
  const foldable = !dense && main.length > (isPhone.value ? 0 : 1)
  const folded = isPhone.value ? tucked : config.folded
  const lines = main.length + (foldable ? 1 : 0)
  const shown = folded && foldable ? [] : lines > room ? main.slice(0, Math.max(0, room - 1)) : main
  const left = main.length - shown.length
  const last = boxes.at(-1)
  useLayoutEffect(() => {
    ctl.layer.head = (tucked ? 4 : top) + (dense ? 1 : rivals.length + shown.length + (foldable ? 1 : 0)) * ROW + 4
    // New rows start empty; the next frame fills them.
    ctl.readSoon()
  })
  return (
    <div ref={root} class={dense ? 'indicator-rows dense' : 'indicator-rows'}>
      {main.length + rivals.length > 0 && (
        <div class={tucked ? 'rows-main tucked' : 'rows-main'} style={{ top: `${tucked ? (config.flip ? 26 : 6) : top}px` }}>
          {rivals.map((r) => (
            <RivalRow key={r.symbol} chart={config.id} r={r} />
          ))}
          {(dense ? main : shown).map((k) => (
            k.meta ? <Row key={k.c.id} chart={config.id} c={k.c} meta={k.meta} volume={volume} /> : <Absent key={k.c.id} chart={config.id} c={k.c} />
          ))}
          {foldable && (
            <div class="fold">
              <button
                type="button"
                aria-expanded={!folded}
                title={folded ? 'Show the indicator names' : 'Hide the indicator names'}
                aria-label={folded ? `Show ${main.length} indicator names` : 'Hide the indicator names'}
                onClick={() => (isPhone.peek() ? setLegendOpen(folded) : updateChart(config.id, { folded: !folded }))}
              >
                {tucked && `${main.length} ${main.length === 1 ? 'indicator' : 'indicators'}`}
                <Glyph shape="chevron" />
                {!isPhone.value && folded && main.length}
              </button>
              {left > 0 && !folded && (
                <button
                  type="button"
                  onClick={() => {
                    selectChart(config.id)
                    overlay.value = { kind: 'indicators' }
                  }}
                >
                  {left} more
                </button>
              )}
            </div>
          )}
        </div>
      )}
      {known.map(
        (k) =>
          k.box &&
          k.meta &&
          k.box.height > 24 && (
            // The chart library's logo stands at the bottom left of the last pane; a low one has no room for both.
            <div key={k.c.id} class="rows-pane" data-logo={k.box === last && k.box.height < 60} data-folded={k.c.folded === true} style={{ top: `${k.box.top}px` }}>
              <Row chart={config.id} c={k.c} meta={k.meta} volume={volume} panel />
            </div>
          ),
      )}
    </div>
  )
}

/** A symbol that the chart is compared with, and its change since the left edge of the screen. */
function RivalRow({ chart, r }: { chart: string; r: Rival }) {
  const { base, quote } = symbolParts(r.symbol, infoOf(r.symbol).value ?? undefined)
  const name = quote ? `${base}/${quote}` : base
  const failed = pool.get(r.symbol, layout.value.charts.find((c) => c.id === chart)?.tf ?? '1h')?.state.value === 'error'
  return (
    <div class="indicator-row rival" data-rival={r.symbol} style={{ color: r.color }}>
      <button
        type="button"
        class="indicator-name"
        title={`${name}: options`}
        onClick={(e) => {
          selectChart(chart)
          openMenu(e.currentTarget, name, [
            { label: `Show ${name} on this chart`, run: () => updateChart(chart, { symbol: r.symbol }) },
            { label: 'Remove', danger: true, run: () => removeRival(chart, r.symbol) },
          ])
        }}
      >
        {name}
      </button>
      {failed ? <small class="indicator-error">not loaded</small> : <span class="indicator-values" />}
    </div>
  )
}

/** A script that is still on its way, or gone. */
function Absent({ chart, c }: { chart: string; c: IndicatorConfig }) {
  // Read so that a name that arrives later is shown.
  void scripts.value
  const name = nameOf(c.kind).short
  const why = troubles.value[c.kind]
  const open = () => {
    selectChart(chart)
    overlay.value = { kind: 'indicators' }
  }
  return (
    <div class="indicator-row" data-off={c.off}>
      <button type="button" class="indicator-name" data-long={name.length > 16} title={why ?? 'Loading'} onClick={open}>
        {name}
      </button>
      {why ? (
        <button type="button" class="indicator-error" title={why} onClick={open}>
          {why === REMOVED ? 'removed' : 'not loaded'}
        </button>
      ) : (
        <small class="indicator-volume">loading</small>
      )}
      {!isPhone.value && (
        <span class="indicator-buttons">
          <button type="button" title="Remove" aria-label={`Remove ${name}`} onClick={() => removeIndicator(chart, c.id, name)}>
            <Icon name="wastebasket" size={16} />
          </button>
        </span>
      )}
    </div>
  )
}

/** What to say where a volume is not all of the market's. */
export const VOLUME = {
  ticks: 'This market has no traded volume. The indicator uses the number of price changes instead.',
  partial: 'The newest bars count only part of the volume. The rest follows after about 15 minutes.',
}

function Row({ chart, c, meta, volume, panel }: { chart: string; c: IndicatorConfig; meta: Meta; volume: '' | keyof typeof VOLUME; panel?: boolean }) {
  const label = labelOf(meta, c)
  const score = statuses.value[c.id]?.score
  const settings = () => {
    // A finger is too wide for one line of small text, so on a phone every row opens the full list.
    overlay.value = isPhone.peek() ? { kind: 'indicators' } : { kind: 'indicator', chart, id: c.id, back: false }
  }
  return (
    <div class="indicator-row" data-indicator={c.id} data-off={c.off}>
      {panel && (
        <button
          type="button"
          class="panel-fold"
          aria-expanded={!c.folded}
          title={c.folded ? 'Open this panel' : 'Shut this panel to one line'}
          aria-label={`${c.folded ? 'Open' : 'Shut'} the ${label} panel`}
          onClick={() => changeIndicator(chart, c.id, { folded: !c.folded })}
        >
          <Glyph shape="chevron" />
        </button>
      )}
      <button type="button" class="indicator-name" data-long={label.length > 16} title={`${meta.name}: settings`} onClick={settings}>
        {label}
      </button>
      <span class="indicator-values" />
      {statuses.value[c.id]?.error && !c.off && (
        <button type="button" class="indicator-error" title={statuses.value[c.id]!.error!} onClick={settings}>
          stopped
        </button>
      )}
      {score && !c.off && (
        <button
          type="button"
          class="indicator-score"
          title="Results of this strategy"
          onClick={() => {
            selectChart(chart)
            overlay.value = { kind: 'results', chart, id: c.id }
          }}
        >
          <b data-up={score[0] > 0} data-down={score[0] < 0}>
            {formatPercent(score[0])}
          </b>{' '}
          {score[1]} {score[1] === 1 ? 'trade' : 'trades'}
        </button>
      )}
      {volume && meta.uses_volume && (
        <small class="indicator-volume" title={VOLUME[volume]}>
          {volume}
        </small>
      )}
      {!isPhone.value && (
        <span class="indicator-buttons">
          <button
            type="button"
            title={c.off ? 'Show' : 'Hide'}
            aria-label={`${c.off ? 'Show' : 'Hide'} ${label}`}
            aria-pressed={!c.off}
            onClick={() => changeIndicator(chart, c.id, { off: !c.off })}
          >
            <Icon name="eye" size={16} />
          </button>
          <button type="button" title="Settings" aria-label={`Settings of ${label}`} onClick={settings}>
            <Icon name="gear" size={16} />
          </button>
          <button type="button" title="Remove" aria-label={`Remove ${label}`} onClick={() => removeIndicator(chart, c.id, label)}>
            <Icon name="wastebasket" size={16} />
          </button>
        </span>
      )}
    </div>
  )
}

/** Runs on every price change and pointer move, so it writes to the page directly. */
export function showIndicatorValues(root: HTMLElement | null, ctl: ChartController, r: Reading): void {
  if (!root) return
  const rivals = root.querySelectorAll<HTMLElement>('[data-rival]')
  if (rivals.length) {
    const now = ctl.rivalsAt(r.index)
    for (const row of rivals) {
      const slot = row.querySelector('.indicator-values')
      const change = now.find((n) => n.symbol === row.dataset['rival'])?.change ?? NaN
      const text = Number.isNaN(change) ? '' : formatPercent(change)
      if (slot && slot.textContent !== text) slot.textContent = text
    }
  }
  for (const row of root.querySelectorAll<HTMLElement>('[data-indicator]')) {
    const slot = row.querySelector<HTMLElement>('.indicator-values')!
    const found = r.index >= 0 ? ctl.layer.values(row.dataset['indicator']!, r.index) : null
    let used = 0
    found?.values.forEach((value, k) => {
      const plot = found.meta.outputs[k]!.plot
      // Eleven pivot levels do not fit in a line; they carry their names on the chart.
      const crowd = found.meta.group === 'script' ? used >= MOST_VALUES : plot === 'step'
      if (found.styles[k]!.off || crowd || Number.isNaN(value)) return
      let cell = slot.children[used] as HTMLElement | undefined
      if (!cell) slot.append((cell = document.createElement('b')))
      const text = formatValue(value, found.meta, r.tick)
      if (cell.textContent !== text) cell.textContent = text
      const { color, down } = found.styles[k]!
      const tone = readable(found.colors[k] ?? (plot === 'histogram' && value < 0 ? down : color))
      if (cell.dataset['tone'] !== tone) {
        cell.dataset['tone'] = tone
        cell.style.color = tone
      }
      used++
    })
    while (slot.children.length > used) slot.lastChild!.remove()
  }
}
