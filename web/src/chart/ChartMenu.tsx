import { hoursOf } from '../data/market'
import type { ChartConfig } from '../lib/workspace'
import { layout, prefs, setPrefs, updateChart } from '../state/app'
import { pickReplay } from '../state/replay'
import { chartAnchor, isPhone, openSearch, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import type { IconName } from '../ui/icon-names'
import { Modal } from '../ui/Modal'
import { takePicture } from './actions'
import { MOST_RIVALS } from './rivals'
import { CHART_TYPES, TYPE_NAMES, type ChartType } from './types'

/** Small pictures of the ways to draw prices. The stroke is the text color; `up` and `down` follow the candles. */
export function TypeGlyph({ type }: { type: ChartType }) {
  return (
    <svg class="type-glyph" viewBox="0 0 24 20" width="24" height="20" aria-hidden="true">
      {type === 'candles' && (
        <>
          <path class="up" d="M6 2v16M3.5 6h5v8h-5z" />
          <path class="down" d="M17 3v14M14.5 5h5v7h-5z" />
        </>
      )}
      {type === 'hollow' && (
        <>
          <path class="up open" d="M6 2v4M6 14v4M3.5 6h5v8h-5z" />
          <path class="down" d="M17 3v14M14.5 5h5v7h-5z" />
        </>
      )}
      {type === 'heikin' && (
        <>
          <path class="up" d="M4 10v8M2 11h4v5H2z" />
          <path class="up" d="M10 5v9M8 7h4v6H8z" />
          <path class="up" d="M16 2v8M14 3h4v6h-4z" />
          <path class="down" d="M22 3v7M20.5 4h3v4h-3z" />
        </>
      )}
      {type === 'bars' && (
        <>
          <path class="up line" d="M6 2v16M2.5 14H6M6 5h3.5" />
          <path class="down line" d="M17 3v14M13.5 6H17M17 13h3.5" />
        </>
      )}
      {type === 'line' && <path class="line" d="M2 15l5-6 5 3 5-8 5 3" />}
      {type === 'area' && (
        <>
          <path class="shade" d="M2 15l5-6 5 3 5-8 5 3v11H2z" />
          <path class="line" d="M2 15l5-6 5 3 5-8 5 3" />
        </>
      )}
    </svg>
  )
}

export function ChartMenuHost() {
  const open = chartAnchor.value
  const config = open && layout.value.charts.find((c) => c.id === open.chart)
  if (!config) return null
  return <ChartMenu config={config} anchor={open.anchor} />
}

function ChartMenu({ config, anchor }: { config: ChartConfig; anchor: Element }) {
  const close = () => {
    chartAnchor.value = null
  }
  return (
    <Modal class="menu chart-menu" label="Chart" anchor={anchor} close={close}>
      <div class="types" role="radiogroup" aria-label="Chart type">
        {CHART_TYPES.map((type) => (
          <button
            type="button"
            role="radio"
            key={type}
            aria-checked={type === config.type}
            class={type === config.type ? 'type on' : 'type'}
            onClick={() => updateChart(config.id, { type })}
          >
            <TypeGlyph type={type} />
            {TYPE_NAMES[type]}
          </button>
        ))}
      </div>
      <div class="chart-switches">
        <Switch label="Flip chart" on={config.flip} press={() => updateChart(config.id, { flip: !config.flip })} />
        <Switch label="Swap colours when flipped" hint="On all charts" on={prefs.value.flipColors} press={() => setPrefs({ flipColors: !prefs.peek().flipColors })} />
        {config.compare.length === 0 && <Switch label="Log scale" on={config.log} press={() => updateChart(config.id, { log: !config.log })} />}
        <Switch label="Volume" on={config.volume} press={() => updateChart(config.id, { volume: !config.volume })} />
        {hoursOf(config.symbol) === 'us_stocks' && (
          <Switch label="Extended hours" on={config.ext} press={() => updateChart(config.id, { ext: !config.ext })} />
        )}
      </div>
      <div class="chart-actions">
        {config.compare.length < MOST_RIVALS && (
          <Action icon="balance-scale" label="Compare with a symbol" hint="" run={() => openSearch('compare')} close={close} />
        )}
        {config.compare.length > 0 && (
          <Action icon="cross-mark" label="Stop comparing" hint="" run={() => updateChart(config.id, { compare: [] })} close={close} />
        )}
        <Action icon="spiral-calendar" label="Go to a date" hint="Alt+G" run={() => (overlay.value = { kind: 'goto' })} close={close} />
        <Action icon="play-button" label="Bar replay" hint="Alt+P" run={pickReplay} close={close} />
        <Action icon="camera" label="Picture" hint="Alt+C" run={() => void takePicture()} close={close} />
      </div>
    </Modal>
  )
}

function Action({ icon, label, hint, run, close }: { icon: IconName; label: string; hint: string; run: () => void; close: () => void }) {
  return (
    <button
      type="button"
      class="menu-item"
      onClick={() => {
        close()
        run()
      }}
    >
      <Icon name={icon} />
      <span>{label}</span>
      {!isPhone.value && <small>{hint}</small>}
    </button>
  )
}

function Switch({ label, hint, on, press }: { label: string; hint?: string; on: boolean; press: () => void }) {
  return (
    <button type="button" class="switch-row" role="switch" aria-checked={on} onClick={press}>
      <span>
        {label}
        {hint && <small>{hint}</small>}
      </span>
      <i class="switch" />
    </button>
  )
}
