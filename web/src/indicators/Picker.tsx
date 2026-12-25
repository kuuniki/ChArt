import { useEffect, useState } from 'preact/hooks'
import { infoOf } from '../data/market'
import { symbolParts } from '../lib/format'
import { gridCount } from '../lib/workspace'
import { activeChart, addIndicator, changeIndicator, copyIndicators, layout, removeIndicator, updateChart } from '../state/app'
import { isScript, loadScripts, nameOf, removeScript, scripts, showScript, troubles } from '../state/scripts'
import { applySet, removeSet, saveSet, setsDoc } from '../state/sets'
import { askName, isPhone, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { labelOf, type IndicatorConfig } from './config'
import { indicators, indicatorsError, loadIndicators } from './engine'
import type { Group } from './types'

const GROUPS: [Group, string][] = [
  ['averages', 'Moving averages'],
  ['bands', 'Bands and channels'],
  ['trend', 'Trend'],
  ['structure', 'Market structure'],
  ['momentum', 'Momentum'],
  ['volatility', 'Volatility'],
  ['volume', 'Volume'],
]

const matches = (text: string, query: string): boolean =>
  query
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.toLowerCase().includes(word))

export function IndicatorPicker() {
  const [query, setQuery] = useState('')
  const lib = indicators.value
  const named = (kind: string) => lib?.find(kind)
  const chart = activeChart.value
  const { base, quote } = symbolParts(chart.symbol, infoOf(chart.symbol).value ?? undefined)
  const close = () => {
    overlay.value = null
  }
  const bring = (text: string) => {
    overlay.value = { kind: 'import', text }
  }
  useEffect(() => {
    void loadIndicators()
    if (!scripts.peek()) void loadScripts()
  }, [])
  const words = query.trim()
  const found = lib?.list.filter((m) => m.group !== 'script' && matches(`${m.name} ${m.short} ${m.id}`, words)) ?? []
  const brought = scripts.value?.filter((s) => matches(`${s.name} ${s.short} ${s.author} tradingview`, words)) ?? []
  const sets = setsDoc().value.value.sets.filter((s) => matches(`${s.name} set`, words))
  /** What a set holds, in a few words. */
  const held = (list: IndicatorConfig[]) =>
    list
      .map((c) => {
        const meta = lib?.find(c.kind)
        return meta ? labelOf(meta, c) : nameOf(c.kind).short
      })
      .join(', ') || 'Only candles'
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
            if (e.key !== 'Enter' || !words) return
            if (brought[0]) void showScript(brought[0].id)
            else if (found[0]) addIndicator(chart.id, found[0], named)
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
        {lib && !words && (
          <section>
            <h3>
              On {base}
              {quote && `/${quote}`}
            </h3>
            <ul>
              {chart.indicators.map((c) => {
                const meta = lib.find(c.kind)
                if (!meta) return isScript(c.kind) ? <Absent key={c.id} chart={chart.id} c={c} /> : null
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
            {gridCount(layout.value.grid) > 1 && chart.indicators.length > 0 && (
              <button type="button" class="button quiet copy-all" onClick={() => copyIndicators(chart.id)}>
                Use these on all {gridCount(layout.value.grid)} charts
              </button>
            )}
          </section>
        )}
        {lib && (sets.length > 0 || (!words && chart.indicators.length > 0)) && (
          <section>
            <h3>Your sets</h3>
            <ul>
              {sets.map((s) => (
                <li class="mine" key={s.id}>
                  <button type="button" class="add-row two" title="Put this set on the chart" onClick={() => applySet(s)}>
                    <span>
                      <b>{s.name}</b>
                      <small class="one-line">{held(s.indicators)}</small>
                    </span>
                  </button>
                  <button type="button" class="square" title="Remove this set" aria-label={`Remove the set ${s.name}`} onClick={() => removeSet(s)}>
                    <Icon name="wastebasket" />
                  </button>
                </li>
              ))}
              {!words && chart.indicators.length > 0 && (
                <li>
                  <button
                    type="button"
                    class="add-row"
                    onClick={() =>
                      askName('Save as a set', 'Save', '', (name) => {
                        saveSet(name)
                        overlay.value = { kind: 'indicators' }
                      })
                    }
                  >
                    <Icon name="floppy-disk" />
                    <span>Save these indicators as a set</span>
                  </button>
                </li>
              )}
            </ul>
          </section>
        )}
        {lib && (brought.length > 0 || !words) && (
          <section>
            <h3>From TradingView</h3>
            <ul>
              {brought.map((s) => (
                <li class="mine" key={s.id}>
                  <button type="button" class="add-row two" onClick={() => void showScript(s.id)}>
                    <span>
                      <b>{s.name}</b>
                      <small>{s.author ? `By ${s.author}` : 'Your own code'}</small>
                    </span>
                    <small>{count(s.id) > 0 && <em>{count(s.id)} on chart</em>}</small>
                    <Icon name="plus" size={16} />
                  </button>
                  <button type="button" class="square" title="Remove from Wickit" aria-label={`Remove ${s.name} from Wickit`} onClick={() => void removeScript(s)}>
                    <Icon name="wastebasket" />
                  </button>
                </li>
              ))}
              {!words && (
                <li>
                  <button type="button" class="add-row" onClick={() => bring('')}>
                    <Icon name="link" />
                    <span>Add one by its link or name</span>
                  </button>
                </li>
              )}
            </ul>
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
                      <button type="button" class="add-row" onClick={() => addIndicator(chart.id, m, named)}>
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
        {lib && words && (
          <section>
            <h3>{found.length + brought.length === 0 ? `Wickit has no indicator called “${words}” yet` : 'Something else?'}</h3>
            <button type="button" class="add-row" onClick={() => bring(words)}>
              <Icon name="link" />
              <span>Look for “{words}” on TradingView</span>
            </button>
          </section>
        )}
      </div>
    </Modal>
  )
}

/** One on the chart whose script is still on its way, or gone. */
function Absent({ chart, c }: { chart: string; c: IndicatorConfig }) {
  // Read so that a name that arrives later is shown.
  void scripts.value
  const { name } = nameOf(c.kind)
  return (
    <li class="mine">
      <span class="mine-name">
        <span class="absent">
          <b>{name}</b>
          <small>{troubles.value[c.kind] ?? 'Loading'}</small>
        </span>
      </span>
      <button type="button" class="square" title="Remove" aria-label={`Remove ${name}`} onClick={() => removeIndicator(chart, c.id, name)}>
        <Icon name="wastebasket" />
      </button>
    </li>
  )
}
