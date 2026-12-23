import { useEffect, useState } from 'preact/hooks'
import { CANDLES } from '../chart/colors'
import { changeIndicator, layout, prefs, removeIndicator } from '../state/app'
import { overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { labelOf, settingOf, SWATCHES, type IndicatorConfig, type PlotStyle, type Setting } from './config'
import { indicators } from './engine'
import { stylesOf } from './layer'
import type { Param } from './types'

const WIDTHS = [1, 1.5, 2, 3]
const SOURCES: Record<string, string> = {
  open: 'Open',
  high: 'High',
  low: 'Low',
  close: 'Close',
  hl2: 'Middle of high and low (hl2)',
  hlc3: 'High, low, close (hlc3)',
  ohlc4: 'Open, high, low, close (ohlc4)',
  hlcc4: 'High, low, close twice (hlcc4)',
}

export function IndicatorSettings({ chart, id, back }: { chart: string; id: string; back: boolean }) {
  const lib = indicators.value
  const config = layout.value.charts.find((c) => c.id === chart)?.indicators.find((i) => i.id === id)
  const meta = config && lib?.find(config.kind)
  const close = () => {
    overlay.value = back ? { kind: 'indicators' } : null
  }
  if (!lib || !config || !meta) return null
  const set = (patch: Partial<Omit<IndicatorConfig, 'id' | 'kind'>>) => changeIndicator(chart, id, patch)
  const style = (output: string, patch: PlotStyle) =>
    set({ styles: { ...config.styles, [output]: { ...config.styles?.[output], ...patch } } })
  const styles = stylesOf(meta, config, CANDLES[prefs.value.colors])
  const label = labelOf(meta, config)
  const changed = Object.keys(config.settings).length > 0 || Object.keys(config.styles ?? {}).length > 0

  return (
    <Modal class="sheet settings-sheet" label={meta.name} close={close}>
      <header class="sheet-head">
        <h2>{meta.name}</h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="settings">
        {meta.params.length > 0 && (
          <section class="group fields">
            {meta.params.map((p) => (
              <Field
                key={p.id}
                param={p}
                value={settingOf(p, config.settings)}
                sources={lib.sources}
                set={(v) => {
                  const settings = { ...config.settings, [p.id]: v }
                  if (v === p.default) delete settings[p.id]
                  set({ settings })
                }}
              />
            ))}
          </section>
        )}
        <section class="group">
          <h2>Lines</h2>
          <ul class="plots">
            {meta.outputs.map((o, k) => {
              if (o.plot === 'hidden') return null
              const s = styles[k]!
              return (
                <Plot
                  key={o.id}
                  name={o.name}
                  color={s.color}
                  width={s.width}
                  off={s.off}
                  hasWidth={o.plot !== 'histogram'}
                  change={(patch) => style(o.id, patch)}
                />
              )
            })}
          </ul>
        </section>
        {meta.cumulative && (
          <p class="fine">This adds up from the first bar that is loaded, so its height differs between charts. Its shape is what counts.</p>
        )}
      </div>
      <footer class="sheet-foot">
        <button
          type="button"
          class="text-button danger"
          onClick={() => {
            close()
            removeIndicator(chart, id, label)
          }}
        >
          Remove
        </button>
        <button type="button" class="text-button" disabled={!changed} onClick={() => set({ settings: {}, styles: {} })}>
          Reset
        </button>
        <button type="button" class="button" onClick={close}>
          Done
        </button>
      </footer>
    </Modal>
  )
}

function Field({ param, value, sources, set }: { param: Param; value: Setting; sources: string[]; set: (v: Setting) => void }) {
  const name = `set-${param.id}`
  if (param.type === 'bool') {
    return (
      <button type="button" class="switch-row" role="switch" aria-checked={value === true} onClick={() => set(!value)}>
        <span>{param.name}</span>
        <i class="switch" />
      </button>
    )
  }
  if (param.type === 'choice' || param.type === 'source') {
    const options = param.type === 'choice' ? param.options : sources
    return (
      <div class="field">
        <label for={name}>{param.name}</label>
        <select id={name} value={String(value)} onChange={(e) => set(e.currentTarget.value)}>
          {options.map((o) => (
            <option key={o} value={o}>
              {param.type === 'source' ? (SOURCES[o] ?? o) : o}
            </option>
          ))}
        </select>
      </div>
    )
  }
  return <NumberField id={name} param={param} value={value as number} set={set} />
}

function NumberField({ id, param, value, set }: { id: string; param: Extract<Param, { type: 'int' | 'float' }>; value: number; set: (v: number) => void }) {
  const [text, setText] = useState(String(value))
  // Reset and the step buttons change the value from outside the box.
  useEffect(() => setText((t) => (Number(t) === value && t.trim() ? t : String(value))), [value])
  const step = param.type === 'float' ? param.step : 1
  const read = (t: string): number | null => {
    const n = Number(t.replace(',', '.'))
    if (!t.trim() || !Number.isFinite(n) || n < param.min || n > param.max) return null
    return param.type === 'int' && !Number.isInteger(n) ? null : n
  }
  const bad = read(text) === null
  const nudge = (by: number) => {
    const digits = (String(step).split('.')[1] ?? '').length
    set(Math.min(param.max, Math.max(param.min, Number((value + by * step).toFixed(Math.max(digits, 0))))))
  }
  return (
    <div class="field">
      <label for={id}>
        {param.name}
        {bad && (
          <small role="alert">
            {param.type === 'int' ? 'A whole number' : 'A number'} from {param.min} to {param.max}
          </small>
        )}
      </label>
      <div class="stepper" data-bad={bad}>
        <button type="button" aria-label={`Lower ${param.name}`} disabled={value <= param.min} onClick={() => nudge(-1)}>
          −
        </button>
        <input
          id={id}
          type="text"
          inputMode={param.type === 'int' && param.min >= 0 ? 'numeric' : 'decimal'}
          autocomplete="off"
          value={text}
          onInput={(e) => {
            const t = e.currentTarget.value
            setText(t)
            const n = read(t)
            if (n !== null) set(n)
          }}
          onBlur={() => setText(String(value))}
          onKeyDown={(e) => {
            const by = e.key === 'ArrowUp' ? 1 : e.key === 'ArrowDown' ? -1 : 0
            if (!by) return
            e.preventDefault()
            nudge(by)
          }}
        />
        <button type="button" aria-label={`Raise ${param.name}`} disabled={value >= param.max} onClick={() => nudge(1)}>
          +
        </button>
      </div>
    </div>
  )
}

function Plot({
  name,
  color,
  width,
  off,
  hasWidth,
  change,
}: {
  name: string
  color: string
  width: number
  off: boolean
  hasWidth: boolean
  change: (patch: PlotStyle) => void
}) {
  const [open, setOpen] = useState(false)
  return (
    <li>
      <div class="plot-row">
        <button type="button" class="square" aria-pressed={!off} title={off ? 'Show' : 'Hide'} aria-label={`${off ? 'Show' : 'Hide'} ${name}`} onClick={() => change({ off: !off })}>
          <Icon name="eye" />
        </button>
        <span class="plot-name" data-off={off}>
          {name}
        </span>
        <button type="button" class="swatch-button" aria-expanded={open} aria-label={`Colour of ${name}`} title="Colour and width" onClick={() => setOpen(!open)}>
          <i style={{ background: color, height: hasWidth ? `${Math.max(2, width * 2)}px` : '14px' }} />
        </button>
      </div>
      {open && (
        <div class="plot-style">
          <div class="swatches" role="radiogroup" aria-label={`Colour of ${name}`}>
            {SWATCHES.map((c) => (
              <button type="button" role="radio" key={c} aria-checked={c === color} aria-label={c} style={{ background: c }} onClick={() => change({ color: c })} />
            ))}
            <label class="own-color" title="Any colour">
              <input type="color" value={color} aria-label="Any colour" onInput={(e) => change({ color: e.currentTarget.value })} />
            </label>
          </div>
          {hasWidth && (
            <div class="segments" role="radiogroup" aria-label={`Width of ${name}`}>
              {WIDTHS.map((w) => (
                <button type="button" role="radio" key={w} aria-checked={w === width} aria-label={`${w} pixels`} onClick={() => change({ width: w })}>
                  <i style={{ height: `${w}px` }} />
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </li>
  )
}
