import { useEffect, useState } from 'preact/hooks'
import { infoOf } from '../data/market'
import { symbolParts } from '../lib/format'
import { gridCount } from '../lib/workspace'
import { activeChart, addIndicator, changeIndicator, copyIndicators, layout, removeIndicator, updateChart } from '../state/app'
import { isPhone, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { labelOf } from './config'
import { indicators, indicatorsError, loadIndicators } from './engine'
import type { Group, Meta } from './types'

const GROUPS: [Group, string][] = [
  ['script', 'From TradingView'],
  ['averages', 'Moving averages'],
  ['bands', 'Bands and channels'],
  ['trend', 'Trend'],
  ['structure', 'Market structure'],
  ['momentum', 'Momentum'],
  ['volatility', 'Volatility'],
  ['volume', 'Volume'],
]

const matches = (m: Meta, query: string): boolean => {
  const text = `${m.name} ${m.short} ${m.credit ? `${m.credit.author} tradingview` : m.id}`.toLowerCase()
  return query
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word))
}

export function IndicatorPicker() {
  const [query, setQuery] = useState('')
  const lib = indicators.value
  const chart = activeChart.value
  const { base, quote } = symbolParts(chart.symbol, infoOf(chart.symbol).value ?? undefined)
  const close = () => {
    overlay.value = null
  }
  useEffect(() => void loadIndicators(), [])
  const found = lib?.list.filter((m) => matches(m, query.trim())) ?? []
  const count = (kind: string) => chart.indicators.filter((i) => i.kind === kind).length

  return (
    <Modal class="sheet search picker" label="Indicators" close={close}>
      <div class="search-box">
        <Icon name="magnifying-glass-tilted-left" />
        <input
          type="text"
          inputMode="search"
          autocomplete="off"
          autocorrect="off"
          spellcheck={false}
          // On a phone the keyboard would cover half the list before anyone asked for it.
          autofocus={!isPhone.value}
          placeholder="Find an indicator"
          aria-label="Find an indicator"
          value={query}
          onInput={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && query.trim() && found[0]) addIndicator(chart.id, found[0])
          }}
        />
        <button type="button" class="text-button" onClick={close}>
          Done
        </button>
      </div>
      <div class="hits">
        {!lib && (
          <div class="empty">
            <p>{indicatorsError.value || 'Loading the indicators'}</p>
            {indicatorsError.value && (
              <button type="button" class="button" onClick={() => void loadIndicators()}>
                Try again
              </button>
            )}
          </div>
        )}
        {lib && !query.trim() && (
          <section>
            <h3>
              On {base}
              {quote && `/${quote}`}
            </h3>
            <ul>
              {chart.indicators.map((c) => {
                const meta = lib.find(c.kind)
                if (!meta) return null
                const label = labelOf(meta, c)
                return (
                  <li class="mine" key={c.id} data-off={c.off}>
                    <button
                      type="button"
                      class="mine-name"
                      onClick={() => {
                        overlay.value = { kind: 'indicator', chart: chart.id, id: c.id, back: true }
                      }}
                    >
                      <span>
                        <b>{label}</b>
                        {!label.startsWith(meta.name) && <small>{meta.name}</small>}
                      </span>
                    </button>
                    <button
                      type="button"
                      class="square"
                      aria-pressed={!c.off}
                      title={c.off ? 'Show' : 'Hide'}
                      aria-label={`${c.off ? 'Show' : 'Hide'} ${label}`}
                      onClick={() => changeIndicator(chart.id, c.id, { off: !c.off })}
                    >
                      <Icon name="eye" />
                    </button>
                    <button
                      type="button"
                      class="square"
                      title="Settings"
                      aria-label={`Settings of ${label}`}
                      onClick={() => {
                        overlay.value = { kind: 'indicator', chart: chart.id, id: c.id, back: true }
                      }}
                    >
                      <Icon name="gear" />
                    </button>
                    <button type="button" class="square" title="Remove" aria-label={`Remove ${label}`} onClick={() => removeIndicator(chart.id, c.id, label)}>
                      <Icon name="wastebasket" />
                    </button>
                  </li>
                )
              })}
              <li class="mine">
                <button
                  type="button"
                  class="switch-row"
                  role="switch"
                  aria-checked={chart.volume}
                  onClick={() => updateChart(chart.id, { volume: !chart.volume })}
                >
                  <span>Volume under the candles</span>
                  <i class="switch" />
                </button>
              </li>
            </ul>
            {gridCount(layout.value.grid) > 1 && (
              <button type="button" class="button quiet copy-all" onClick={() => copyIndicators(chart.id)}>
                Use these on all {gridCount(layout.value.grid)} charts
              </button>
            )}
          </section>
        )}
        {GROUPS.map(([group, title]) => {
          const list = found.filter((m) => m.group === group)
          return (
            list.length > 0 && (
              <section key={group}>
                <h3>{title}</h3>
                <ul>
                  {list.map((m) => (
                    <li key={m.id}>
                      <button type="button" class="add-row" onClick={() => addIndicator(chart.id, m)}>
                        <span>{m.name}</span>
                        <small>{count(m.id) > 0 ? <em>{count(m.id)} on chart</em> : m.short}</small>
                        <Icon name="plus" size={16} />
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )
          )
        })}
        {lib && found.length === 0 && <p class="empty">No indicator matches “{query.trim()}”.</p>}
      </div>
    </Modal>
  )
}
