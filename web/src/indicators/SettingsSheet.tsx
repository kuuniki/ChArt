import type { ComponentChildren } from 'preact'
import { useEffect, useState } from 'preact/hooks'
import { chartColors } from '../chart/colors'
import { formatPercent } from '../lib/format'
import { changeIndicator, layout, prefs, removeIndicator, selectChart } from '../state/app'
import { fetching, renewScript, scripts } from '../state/scripts'
import { overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { ColorChoice } from '../ui/ColorChoice'
import { Modal } from '../ui/Modal'
import { labelOf, settingOf, type IndicatorConfig, type PlotStyle, type Setting } from './config'
import { indicators } from './engine'
import { stylesOf } from './layer'
import { statuses } from './status'
import type { Meta, Output, Param } from './types'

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

/** What a script can ask for by name. */
const SPANS: [string, string][] = [
  ['', 'Same as the chart'],
  ['1', '1 minute'],
  ['5', '5 minutes'],
  ['15', '15 minutes'],
  ['30', '30 minutes'],
  ['60', '1 hour'],
  ['120', '2 hours'],
  ['240', '4 hours'],
  ['D', '1 day'],
  ['W', '1 week'],
  ['M', '1 month'],
]
const sameSpan = (v: string): string => (/^1[DWM]$/.test(v) ? v.slice(1) : v)

/** Params under their headings, in the order in which the headings first come up. */
function grouped(params: readonly Param[]): [string, Param[]][] {
  const groups = new Map<string, Param[]>()
  for (const p of params) {
    const list = groups.get(p.group ?? '')
    if (list) list.push(p)
    else groups.set(p.group ?? '', [p])
  }
  return [...groups]
}

const NEVER: ReadonlySet<string> = new Set(['hidden', 'tint', 'alert'])
/** Many things in colors of their own: they can only be shown or hidden. */
const MANY: ReadonlySet<string> = new Set(['shape', 'background', 'candles', 'ohlc'])
const THIN: ReadonlySet<string> = new Set(['histogram', 'mark', 'columns'])
/** What a script itself hides comes last. */
const drawn = (meta: Meta): Output[] => meta.outputs.filter((o) => !NEVER.has(o.plot)).sort((a, b) => Number(a.off) - Number(b.off))

export function IndicatorSettings({ chart, id, back }: { chart: string; id: string; back: boolean }) {
  const lib = indicators.value
  const [busy, setBusy] = useState(false)
  const on = layout.value.charts.find((c) => c.id === chart)
  const config = on?.indicators.find((i) => i.id === id)
  const meta = config && lib?.find(config.kind)
  const close = () => {
    overlay.value = back ? { kind: 'indicators' } : null
  }
  if (!lib || !on || !config || !meta) return null
  const set = (patch: Partial<Omit<IndicatorConfig, 'id' | 'kind'>>) => changeIndicator(chart, id, patch)
  const style = (output: string, patch: PlotStyle) =>
    set({ styles: { ...config.styles, [output]: { ...config.styles?.[output], ...patch } } })
  const status = statuses.value[id]
  // As the chart draws them, which on a flipped one may be with up and down exchanged.
  const styles = stylesOf(meta, config, chartColors(prefs.value, on), status?.looks)
  const { credit } = meta
  const script = scripts.value?.find((s) => s.id === meta.id)
  const label = labelOf(meta, config)
  const changed = Object.keys(config.settings).length > 0 || Object.keys(config.styles ?? {}).length > 0

  return (
    <Modal class="sheet settings-sheet" label={meta.name} close={close}>
      <header class="sheet-head">
        <h2>{meta.name}</h2>
        <button
          type="button"
          class="square"
          aria-label="New alert"
          title="New alert on this indicator"
          onClick={() => {
            selectChart(chart)
            overlay.value = { kind: 'alert', id: null, indicator: id }
          }}
        >
          <Icon name="bell" />
        </button>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="settings">
        {credit && (
          <p class="fine credit">
            {credit.author ? `By ${credit.author}` : credit.link ? 'By an unknown author' : 'Your own code'}
            {credit.licence && `, ${credit.licence}`}
            {/^https:\/\//.test(credit.link) && (
              <>
                {'. '}
                <a href={credit.link} target="_blank" rel="noreferrer">
                  See it on TradingView
                </a>
              </>
            )}
          </p>
        )}
        {status?.error && (
          <p class="alert" role="alert">
            {status.error}
          </p>
        )}
        {status?.score && (
          <button type="button" class="button quiet to-results" onClick={() => (overlay.value = { kind: 'results', chart, id })}>
            Results: {formatPercent(status.score[0])} in {status.score[1]} {status.score[1] === 1 ? 'trade' : 'trades'}
          </button>
        )}
        {grouped(meta.params).map(([title, params]) => (
          <section class="group fields" key={title}>
            {title && <h2>{title}</h2>}
            {params.map((p) => (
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
        ))}
        {drawn(meta).length > 0 && (
          <section class="group">
            <h2>{meta.group === 'script' ? 'On the chart' : 'Lines'}</h2>
            <ul class="plots">
              {drawn(meta).map((o) => {
                const s = styles[meta.outputs.indexOf(o)]!
                return (
                  <Plot
                    key={o.id}
                    name={o.name}
                    color={s.color}
                    width={s.width}
                    off={s.off}
                    hasColor={!MANY.has(o.plot)}
                    hasWidth={!THIN.has(o.plot)}
                    change={(patch) => style(o.id, patch)}
                  />
                )
              })}
            </ul>
          </section>
        )}
        {meta.cumulative && (
          <p class="fine">This adds up from the first bar that is loaded, so its height differs between charts. Its shape is what counts.</p>
        )}
        {meta.group === 'script' && (
          <section class="group">
            <h2>Code</h2>
            {script?.version && <p class="fine script-version">Version {script.version} from TradingView</p>}
            <div class="code-buttons">
              <button
                type="button"
                class="button quiet"
                onClick={() => {
                  overlay.value = { kind: 'code', id: meta.id }
                }}
              >
                See or change it
              </button>
              {script?.version && fetching.value && (
                <button
                  type="button"
                  class="button quiet"
                  disabled={busy}
                  onClick={() => {
                    setBusy(true)
                    void renewScript(script).finally(() => setBusy(false))
                  }}
                >
                  {busy ? 'Looking…' : 'Get the newest version'}
                </button>
              )}
            </div>
          </section>
        )}
        {status && status.notes.length > 0 && (
          <section class="group">
            <h2>Not the same as on TradingView</h2>
            <ul class="script-notes">
              {status.notes.map((note) => (
                <li key={note}>{note}</li>
              ))}
            </ul>
          </section>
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

type Set = (v: Setting) => void

/** One setting: its name, what it does for those who ask, and the control. */
function Row({ id, param, error, long, children }: { id?: string; param: Param; error?: string | false; long?: boolean; children: ComponentChildren }) {
  const [told, setTold] = useState(false)
  const name = (
    <>
      {param.name}
      {error && <small role="alert">{error}</small>}
    </>
  )
  return (
    <div class="setting">
      <div class="field" data-long={long}>
        <span class="field-name">
          {id ? <label for={id}>{name}</label> : <span>{name}</span>}
          {param.tip && (
            <button type="button" class="explain" aria-expanded={told} aria-label={`What ${param.name} does`} title="What this does" onClick={() => setTold(!told)}>
              ?
            </button>
          )}
        </span>
        {children}
      </div>
      {told && <p class="fine">{param.tip}</p>}
    </div>
  )
}

function Field({ param, value, sources, set }: { param: Param; value: Setting; sources: string[]; set: Set }) {
  const id = `set-${param.id}`
  switch (param.type) {
    case 'bool':
      return (
        <Row id={id} param={param}>
          <button type="button" id={id} class="switch-button" role="switch" aria-checked={value === true} onClick={() => set(!value)}>
            <i class="switch" />
          </button>
        </Row>
      )
    case 'choice':
      return (
        <Row id={id} param={param}>
          <Select id={id} value={String(value)} options={param.options.map((o) => [o, o])} set={set} />
        </Row>
      )
    case 'source':
      return (
        <Row id={id} param={param}>
          <Select id={id} value={String(value)} options={sources.map((o) => [o, SOURCES[o] ?? o])} set={set} />
        </Row>
      )
    case 'span': {
      const now = sameSpan(String(value))
      const options = SPANS.some(([v]) => v === now) ? SPANS : [...SPANS, [now, now] satisfies [string, string]]
      return (
        <Row id={id} param={param}>
          <Select id={id} value={now} options={options} set={(v) => set(v === sameSpan(param.default) ? param.default : v)} />
        </Row>
      )
    }
    case 'color':
      return <ColorField param={param} value={String(value)} set={set} />
    case 'text':
      // The script runs again when the text is finished, not at every letter.
      return (
        <Row id={id} param={param} long={param.long}>
          {param.long ? (
            <textarea id={id} rows={3} spellcheck={false} value={String(value)} onChange={(e) => set(e.currentTarget.value)} />
          ) : (
            <input id={id} type="text" autocomplete="off" spellcheck={false} value={String(value)} onChange={(e) => set(e.currentTarget.value)} />
          )}
        </Row>
      )
    case 'time':
      return (
        <Row id={id} param={param}>
          <input
            id={id}
            type="datetime-local"
            value={localTime(value as number)}
            onChange={(e) => {
              const at = new Date(e.currentTarget.value).getTime()
              if (Number.isFinite(at)) set(at)
            }}
          />
        </Row>
      )
    default:
      return <NumberField id={id} param={param} value={value as number} set={set} />
  }
}

/** The form that the browser's date field reads, in the time of this device. */
function localTime(ms: number): string {
  const d = new Date(ms)
  const two = (n: number) => String(n).padStart(2, '0')
  return `${String(d.getFullYear()).padStart(4, '0')}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}`
}

function Select({ id, value, options, set }: { id: string; value: string; options: [string, string][]; set: (v: string) => void }) {
  return (
    <select id={id} value={value} onChange={(e) => set(e.currentTarget.value)}>
      {options.map(([v, text]) => (
        <option key={v} value={v}>
          {text}
        </option>
      ))}
    </select>
  )
}

function ColorField({ param, value, set }: { param: Param; value: string; set: (v: string) => void }) {
  const [open, setOpen] = useState(false)
  return (
    <div>
      <Row param={param}>
        <button type="button" class="swatch-button" aria-expanded={open} aria-label={`Colour: ${param.name}`} title="Colour" onClick={() => setOpen(!open)}>
          <i style={{ background: value, height: '14px' }} />
        </button>
      </Row>
      {open && (
        <div class="plot-style">
          <ColorChoice label={param.name} value={value} clear set={set} />
        </div>
      )}
    </div>
  )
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
    <Row id={id} param={param} error={bad && `${param.type === 'int' ? 'A whole number' : 'A number'} from ${param.min} to ${param.max}`}>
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
    </Row>
  )
}

function Plot({
  name,
  color,
  width,
  off,
  hasColor,
  hasWidth,
  change,
}: {
  name: string
  color: string
  width: number
  off: boolean
  hasColor: boolean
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
        {hasColor && (
          <button type="button" class="swatch-button" aria-expanded={open} aria-label={`Colour of ${name}`} title={hasWidth ? 'Colour and width' : 'Colour'} onClick={() => setOpen(!open)}>
            <i style={{ background: color, height: hasWidth ? `${Math.max(2, width * 2)}px` : '14px' }} />
          </button>
        )}
      </div>
      {open && (
        <div class="plot-style">
          <ColorChoice label={`Colour of ${name}`} value={color} set={(c) => change({ color: c })} />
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
