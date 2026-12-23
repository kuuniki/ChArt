import type { Meta, Param } from './types'

export type Setting = number | string | boolean

export interface PlotStyle {
  color?: string
  width?: number
  off?: boolean
}

/** One indicator on one chart, as it is saved. Only settings that differ from the defaults are kept. */
export interface IndicatorConfig {
  id: string
  kind: string
  settings: Record<string, Setting>
  styles?: Record<string, PlotStyle>
  off?: boolean
}

export const MAX_INDICATORS = 30

type Obj = Record<string, unknown>
const isObj = (x: unknown): x is Obj => typeof x === 'object' && x !== null && !Array.isArray(x)
const isSetting = (x: unknown): x is Setting =>
  typeof x === 'string' || typeof x === 'boolean' || (typeof x === 'number' && Number.isFinite(x))

/** Unknown kinds stay: a newer version of the app may have saved them. The chart skips them. */
export function migrateIndicators(raw: unknown, newId: () => string): IndicatorConfig[] {
  if (!Array.isArray(raw)) return []
  const seen = new Set<string>()
  const out: IndicatorConfig[] = []
  for (const entry of raw.slice(0, MAX_INDICATORS)) {
    if (!isObj(entry) || typeof entry['kind'] !== 'string') continue
    const id = typeof entry['id'] === 'string' && entry['id'] && !seen.has(entry['id']) ? entry['id'] : newId()
    seen.add(id)
    const given = isObj(entry['settings']) ? Object.entries(entry['settings']) : []
    const settings = Object.fromEntries(given.filter((pair): pair is [string, Setting] => isSetting(pair[1])))
    const styles = isObj(entry['styles']) ? cleanStyles(entry['styles']) : undefined
    out.push({ ...entry, id, kind: entry['kind'], settings, ...(styles ? { styles } : {}), off: entry['off'] === true })
  }
  return out
}

const COLOR = /^#([0-9a-f]{6}|[0-9a-f]{8})$/i

function cleanStyles(raw: Obj): Record<string, PlotStyle> {
  const out: Record<string, PlotStyle> = {}
  for (const [key, value] of Object.entries(raw)) {
    if (!isObj(value)) continue
    const { color, width, off } = value
    out[key] = {
      ...(typeof color === 'string' && COLOR.test(color) ? { color } : {}),
      ...(typeof width === 'number' && width >= 1 && width <= 4 ? { width } : {}),
      // A script can start with a line hidden, so shown is worth saving too.
      ...(typeof off === 'boolean' ? { off } : {}),
    }
  }
  return out
}

/** The saved value when the setting still accepts it, otherwise the default. */
export function settingOf(param: Param, settings: Record<string, Setting>): Setting {
  const v = settings[param.id]
  switch (param.type) {
    case 'int':
    case 'float': {
      const whole = param.type === 'float' || Number.isInteger(v)
      return typeof v === 'number' && whole && v >= param.min && v <= param.max ? v : param.default
    }
    case 'bool':
      return typeof v === 'boolean' ? v : param.default
    case 'choice':
      return typeof v === 'string' && param.options.includes(v) ? v : param.default
    case 'source':
      return typeof v === 'string' && v ? v : param.default
    case 'color':
      return typeof v === 'string' && COLOR.test(v) ? v : param.default
    case 'text':
    case 'span':
      return typeof v === 'string' ? v : param.default
    case 'time':
      return typeof v === 'number' ? v : param.default
  }
}

export function settingsOf(meta: Meta, config: IndicatorConfig): Record<string, Setting> {
  return Object.fromEntries(meta.params.map((p) => [p.id, settingOf(p, config.settings)]))
}

/** "EMA 20", "BB 20 2", "RSI 14": the numbers people compare, and words only when they were changed. */
export function labelOf(meta: Meta, config: IndicatorConfig): string {
  const parts = [meta.short]
  if (meta.group === 'script') {
    // Scripts have dozens of settings and a name that says enough. Changed numbers tell two copies apart.
    const changed = meta.params.map((p) => [p, settingOf(p, config.settings)] as const).filter(([p, v]) => v !== p.default)
    return [meta.short, ...changed.flatMap(([p, v]) => (p.type === 'int' || p.type === 'float' ? [String(v)] : [])).slice(0, 3)].join(' ')
  }
  for (const p of meta.params) {
    const v = settingOf(p, config.settings)
    if (p.id === 'open_hour' || p.id === 'ma_length' || (p.id === 'offset' && v === 0)) continue
    if (p.type === 'int' || p.type === 'float') parts.push(String(v))
    else if (v !== p.default && p.type !== 'bool') parts.push(String(v))
  }
  return parts.join(' ')
}

export const SWATCHES = ['#e8b84a', '#6aa9e9', '#e08d5b', '#58c0b4', '#b48be4', '#d977b8', '#7cc36a', '#e5657a', '#ece6ee', '#a89fb1']
const LENGTHS = [21, 50, 100, 200]

/** A second average of the same kind starts with another length and colour, so that both can be told apart. */
export function freshIndicator(meta: Meta, present: readonly IndicatorConfig[], id: string): IndicatorConfig {
  const made: IndicatorConfig = { id, kind: meta.id, settings: {}, off: false }
  const twins = present.filter((c) => c.kind === meta.id)
  const [line, ...others] = meta.outputs
  if (meta.group !== 'averages' || !line || others.length || !twins.length) return made
  const length = meta.params.find((p) => p.id === 'length')
  if (length) {
    const taken = twins.map((c) => settingOf(length, c.settings))
    const next = [length.default as number, ...LENGTHS].find((n) => !taken.includes(n))
    if (next !== undefined && next !== length.default) made.settings = { length: next }
  }
  const used = present.map((c) => c.styles?.[line.id]?.color ?? (c.kind === meta.id ? line.color : ''))
  const color = SWATCHES.find((c) => !used.includes(c))
  if (color) made.styles = { [line.id]: { color } }
  return made
}

const DAY = 86400
const PERIODS: Record<string, number> = {
  Session: DAY,
  Day: DAY,
  Week: 7 * DAY,
  Month: 31 * DAY,
  Quarter: 92 * DAY,
  Year: 366 * DAY,
}

/**
 * How many bars the chart must hold before the newest values are right. Averages that look back for
 * ever need a run-up of several lengths, or they differ from what other charts show.
 */
export function barsNeeded(meta: Meta, config: IndicatorConfig, tfSeconds: number): number {
  // Scripts look back in ways that nobody can tell from outside. Alerts on the server start as far back.
  let need = meta.group === 'script' ? 1500 : 0
  for (const p of meta.params) {
    const v = settingOf(p, config.settings)
    if (p.type === 'int' && p.id !== 'open_hour') need = Math.max(need, 500 + 4 * (v as number))
    if (p.type === 'choice' && (p.id === 'anchor' || p.id === 'period')) {
      const auto = tfSeconds <= 900 ? DAY : tfSeconds < DAY ? 7 * DAY : tfSeconds === DAY ? 31 * DAY : 366 * DAY
      const length = PERIODS[v as string] ?? auto
      need = Math.max(need, Math.min(4000, 200 + Math.ceil((2 * length) / tfSeconds)))
    }
  }
  return need
}
