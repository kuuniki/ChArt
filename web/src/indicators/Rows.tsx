import type { RefObject } from 'preact'
import { useLayoutEffect } from 'preact/hooks'
import type { ChartController, Reading } from '../chart/controller'
import { formatPrice, formatVolume } from '../lib/format'
import type { ChartConfig } from '../lib/workspace'
import { changeIndicator, removeIndicator } from '../state/app'
import { isPhone, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { labelOf, type IndicatorConfig } from './config'
import type { Indicators } from './engine'
import type { Meta } from './types'

export const formatValue = (value: number, meta: Meta, tick: number): string =>
  meta.format === 'price' ? formatPrice(value, tick) : meta.format === 'volume' ? formatVolume(value) : value.toFixed(2)

/** Names, current values and buttons of a chart's indicators, over the pane each one is drawn in. */
export function IndicatorRows({
  config,
  ctl,
  lib,
  root,
  dense,
}: {
  config: ChartConfig
  ctl: ChartController
  lib: Indicators
  root: RefObject<HTMLDivElement | null>
  /** Many small charts: names only, side by side. */
  dense: boolean
}) {
  const boxes = ctl.layer.panes.value
  const known = config.indicators.flatMap((c) => {
    const meta = lib.find(c.kind)
    return meta ? [{ c, meta, box: boxes.find((b) => b.id === c.id) }] : []
  })
  // New rows start empty; the next frame fills them.
  useLayoutEffect(() => ctl.readSoon())
  const main = known.filter((k) => !k.box)
  return (
    <div ref={root} class={dense ? 'indicator-rows dense' : 'indicator-rows'}>
      {main.length > 0 && (
        <div class="rows-main">
          {main.map((k) => (
            <Row key={k.c.id} chart={config.id} c={k.c} meta={k.meta} />
          ))}
        </div>
      )}
      {known.map(
        (k) =>
          k.box &&
          k.box.height > 24 && (
            <div key={k.c.id} class="rows-pane" style={{ top: `${k.box.top}px` }}>
              <Row chart={config.id} c={k.c} meta={k.meta} />
            </div>
          ),
      )}
    </div>
  )
}

function Row({ chart, c, meta }: { chart: string; c: IndicatorConfig; meta: Meta }) {
  const label = labelOf(meta, c)
  const settings = () => {
    // A finger is too wide for one line of small text, so on a phone every row opens the full list.
    overlay.value = isPhone.peek() ? { kind: 'indicators' } : { kind: 'indicator', chart, id: c.id, back: false }
  }
  return (
    <div class="indicator-row" data-indicator={c.id} data-off={c.off}>
      <button type="button" class="indicator-name" title={`${meta.name}: settings`} onClick={settings}>
        {label}
      </button>
      <span class="indicator-values" />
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
  for (const row of root.querySelectorAll<HTMLElement>('[data-indicator]')) {
    const slot = row.querySelector<HTMLElement>('.indicator-values')!
    const found = r.index >= 0 ? ctl.layer.values(row.dataset['indicator']!, r.index) : null
    let used = 0
    found?.values.forEach((value, k) => {
      const plot = found.meta.outputs[k]!.plot
      // Eleven pivot levels do not fit in a line; they carry their names on the chart.
      if (found.styles[k]!.off || plot === 'step' || Number.isNaN(value)) return
      let cell = slot.children[used] as HTMLElement | undefined
      if (!cell) slot.append((cell = document.createElement('b')))
      const text = formatValue(value, found.meta, r.tick)
      if (cell.textContent !== text) cell.textContent = text
      const { color, down } = found.styles[k]!
      const tone = plot === 'histogram' && value < 0 ? down : color
      if (cell.dataset['tone'] !== tone) {
        cell.dataset['tone'] = tone
        cell.style.color = tone
      }
      used++
    })
    while (slot.children.length > used) slot.lastChild!.remove()
  }
}
