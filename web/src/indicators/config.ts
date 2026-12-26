import { NUMBERS, type Meta, type Param } from './types'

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
  /** Its own panel is shut to one line. */
  folded?: boolean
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

/** The palette before it was spread out. Lines saved in it follow, or old and new ones would sit side by side, nearly alike. */
const FORMER: Record<string, string> = {
  '#6aa9e9': '#3790c9',
  '#e08d5b': '#c47901',
  '#58c0b4': '#49d6f6',
  '#b48be4': '#b095ff',
  '#d977b8': '#ffa3c1',
}
/** The colour that took the place of one from the palette before. How far it can be seen through stays. */
const renewed = (color: string): string => {
  const now = FORMER[color.slice(0, 7).toLowerCase()]
  return now ? now + color.slice(7) : color
}

function cleanStyles(raw: Obj): Record<string, PlotStyle> {
  const out: Record<string, PlotStyle> = {}
  for (const [key, value] of Object.entries(raw)) {
    if (!isObj(value)) continue
    const { color, width, off } = value
    out[key] = {
      ...(typeof color === 'string' && COLOR.test(color) ? { color: renewed(color) } : {}),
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

/** Line colours, in the order a chart hands them out. `crates/indicators/src/palette.rs` names the ones that indicators start in. */
export const SWATCHES = ['#e8b84a', '#3790c9', '#c47901', '#49d6f6', '#b095ff', '#ffa3c1', '#7cc36a', '#e5657a', '#ece6ee', '#a89fb1']
/** Green and rose mean up and down, so no line gets them unasked. */
const SIGNS: ReadonlySet<string> = new Set(['#7cc36a', '#e5657a'])
const plain = (color: string): string => color.slice(0, 7).toLowerCase()
const LENGTHS = [21, 50, 100, 200]

/** The dark ground of the charts (`GROUND` in `draw/tools.ts`), and how much a line must stand out from it (WCAG 3:1 for graphics). */
const GROUND = '#1b1820'
const MIN_CONTRAST = 3
const channel = (c: number): number => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
const luminance = (hex: string): number => {
  const [r, g, b] = [1, 3, 5].map((i) => channel(parseInt(hex.slice(i, i + 2), 16) / 255))
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
}
const contrast = (a: string, b: string): number => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number]
  return (hi + 0.05) / (lo + 0.05)
}
/** The same hue, mixed toward white a step at a time, until it can be seen on the ground. */
function seeable(color: string): string {
  for (let step = 0; step <= 10; step++) {
    const t = step / 10
    const lighter = [1, 3, 5]
      .map((i) => {
        const from = parseInt(color.slice(i, i + 2), 16)
        return Math.round(from + (255 - from) * t)
          .toString(16)
          .padStart(2, '0')
      })
      .join('')
    if (contrast(`#${lighter}`, GROUND) >= MIN_CONTRAST) return `#${lighter}`
  }
  return '#ffffff'
}

/** The colours of the lines that indicators draw over the candles. `find` gives the description of a kind. */
export function lineColors(present: readonly IndicatorConfig[], find: (kind: string) => Meta | undefined): Set<string> {
  const used = new Set<string>()
  for (const c of present) {
    const meta = find(c.kind)
    if (!meta || meta.pane === 'separate') continue
    for (const o of meta.outputs) if (NUMBERS.has(o.plot)) used.add(plain(c.styles?.[o.id]?.color ?? o.color))
  }
  return used
}

/**
 * A second average of the same kind starts with another length. And no line over the candles starts in a colour
 * that another one there has, so that all can be told apart. `find` names the other indicators on the chart,
 * and `taken` holds the colours of the lines there that are no indicators: the symbols it is compared with.
 */
export function freshIndicator(
  meta: Meta,
  present: readonly IndicatorConfig[],
  id: string,
  find?: (kind: string) => Meta | undefined,
  taken: readonly string[] = [],
): IndicatorConfig {
  const made: IndicatorConfig = { id, kind: meta.id, settings: {}, off: false }
  const twins = present.filter((c) => c.kind === meta.id)
  const [line, ...others] = meta.outputs
  const length = meta.params.find((p) => p.id === 'length')
  if (meta.group === 'averages' && line && !others.length && twins.length && length) {
    const taken = twins.map((c) => settingOf(length, c.settings))
    const next = [length.default as number, ...LENGTHS].find((n) => !taken.includes(n))
    if (next !== undefined && next !== length.default) made.settings = { length: next }
  }
  // A script with colour settings has its colours chosen there, and a line given a colour here would not follow them.
  if (meta.group === 'script' && meta.params.some((p) => p.type === 'color')) return made
  // A pane of its own is shared with nothing. A script keeps the colours in its code unless one of them is the colour
  // of another line here, or cannot be seen on the ground: then it takes one that is.
  const alone = meta.pane === 'separate'
  const used = alone ? new Set<string>() : lineColors(present, (kind) => (kind === meta.id ? meta : find?.(kind)))
  if (!alone) for (const color of taken) used.add(plain(color))
  const own = new Set(meta.outputs.map((o) => plain(o.color)))
  // Two lines that share a colour, like the edges of a band, still share one.
  const moved = new Map<string, string>()
  const styles: Record<string, PlotStyle> = {}
  for (const o of meta.outputs) {
    const from = plain(o.color)
    // A line that changes colour bar by bar keeps doing so, and a fully transparent one stays hidden.
    const hidden = o.color.length > 7 && o.color.endsWith('00')
    if (!NUMBERS.has(o.plot) || SIGNS.has(from) || o.tint || hidden) continue
    if (used.has(from)) {
      const to = moved.get(from) ?? SWATCHES.find((c) => !SIGNS.has(c) && !used.has(c) && !own.has(c))
      if (!to) continue
      moved.set(from, to)
      used.add(to)
      styles[o.id] = { color: to + o.color.slice(7) }
    } else if (contrast(from, GROUND) < MIN_CONTRAST) {
      // How far a colour can be seen through stays, as it does for the colours saved before.
      styles[o.id] = { color: seeable(from) + o.color.slice(7) }
    }
  }
  if (Object.keys(styles).length) made.styles = styles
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
