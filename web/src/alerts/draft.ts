import { labelOf, settingsOf, type IndicatorConfig } from '../indicators/config'
import { NUMBERS, type Meta, type Output } from '../indicators/types'
import { TOOLS } from '../draw/tools'
import type { Drawing, Kind } from '../draw/types'
import { formatPrice, guessTick } from '../lib/format'
import type { Alert, Condition, Operand } from './types'

/** Something that an alert can watch, with the scale it is drawn on. */
export interface Choice {
  key: string
  label: string
  operand: Operand
  /** Two lines can only meet when they share a scale: 'price', or one indicator in its own panel. */
  scale: string
  /** Heights that people usually watch for, such as 70 for RSI. */
  levels: number[]
  /** The indicator that it is listed under, where one has many. */
  group?: string
  name?: string
  /** It appears on some bars, instead of having a value on each. */
  signal?: Signal
}

export interface Signal {
  /** What the alert says, as its author wrote it. */
  message: string
  /** An order that is filled: that happens within a bar. */
  order: boolean
}

export const PRICE: Choice = { key: 'price', label: 'Price', operand: { type: 'price' }, scale: 'price', levels: [] }
export const LEVEL = 'level'

export type Trigger = 'any' | 'up' | 'down' | 'above' | 'below'
export const TRIGGERS: [Trigger, string][] = [
  ['any', 'crosses'],
  ['up', 'crosses above'],
  ['down', 'crosses below'],
  ['above', 'is above'],
  ['below', 'is below'],
]

/** Drawn lines that have one price at every moment. */
const LINES: readonly Kind[] = ['trend', 'ray', 'extended', 'hline', 'hray']
export const canAlert = (d: Pick<Drawing, 'kind'>): boolean => LINES.includes(d.kind)

/** The trades of a strategy. */
const ORDERS: readonly string[] = ['buy', 'sell', 'close_buy', 'close_sell']
/** The texts that a script makes itself. */
const SPOKEN = 'alert'

const MINUTE = 60
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR
type Repeat = Alert['repeat']
const REPEATS: [string, string][] = [
  ['once', 'Only once'],
  ['oncePerBar', 'Once per bar'],
  [String(15 * MINUTE), 'At most every 15 minutes'],
  [String(HOUR), 'At most every hour'],
  [String(4 * HOUR), 'At most every 4 hours'],
  [String(DAY), 'At most once a day'],
]
export const waitOf = (r: Repeat): string => (r.type === 'every' ? String(r.cooldownSecs) : r.type)
export const repeatOf = (key: string): Repeat =>
  key === 'once' || key === 'oncePerBar' ? { type: key } : { type: 'every', cooldownSecs: Number(key) }
/** The choices, with the one that is set even when it is not a usual one. */
export const withWait = (r: Repeat): [string, string][] =>
  r.type !== 'every' || REPEATS.some(([key]) => key === waitOf(r))
    ? REPEATS
    : [...REPEATS, [waitOf(r), `At most every ${Math.round(r.cooldownSecs / MINUTE) || 1} minutes`]]

export const ENDS: [name: string, days: number][] = [
  ['In a day', 1],
  ['In a week', 7],
  ['In a month', 30],
]
/** The moment that a choice stands for: a number of days, 'never', or the date that was set before. */
export const endOf = (choice: string, kept: number | null, now = Date.now() / 1000): number | null =>
  choice === 'never' ? null : choice === 'kept' ? kept : Math.round(now) + Number(choice) * DAY

export function keyOf(o: Operand): string {
  switch (o.type) {
    case 'price':
      return 'price'
    case 'level':
      return LEVEL
    case 'drawing':
      return `drawing ${o.id}`
    case 'indicator': {
      const params = Object.entries(o.params).sort(([a], [b]) => (a < b ? -1 : 1))
      return `${o.id} ${JSON.stringify(params)} ${o.output}`
    }
  }
}

/** Two trend lines need more than their name, so each says where it begins. */
export function lineChoices(drawings: readonly Drawing[], log: boolean, tick: number, date: (t: number) => string): Choice[] {
  const made = drawings.filter(canAlert).map((d) => ({ d, choice: lineChoice(d, log, tick) }))
  return made.map(({ d, choice }) => {
    const twins = made.filter((m) => m.choice.label === choice.label).length > 1
    const start = Math.min(...d.points.map((p) => p.time))
    return twins ? { ...choice, label: `${choice.label} from ${date(start)}` } : choice
  })
}

export function lineChoice(d: Drawing, log: boolean, tick: number): Choice {
  const name = TOOLS[d.kind].name
  const flat = d.kind === 'hline' || d.kind === 'hray'
  const label = flat && d.points[0] ? `${name} at ${formatPrice(d.points[0].price, tick)}` : name
  const operand: Operand = { type: 'drawing', id: d.id, label: name.toLowerCase(), log }
  return { key: keyOf(operand), label, operand, scale: 'price', levels: [] }
}

/** Every line and signal of the indicators on a chart. Two copies with the same settings are one. */
export function indicatorChoices(configs: readonly IndicatorConfig[], find: (kind: string) => Meta | undefined): Choice[] {
  const out = new Map<string, Choice>()
  for (const config of configs) {
    const meta = find(config.kind)
    if (!meta) continue
    const name = labelOf(meta, config)
    const script = meta.group === 'script'
    const params = settingsOf(meta, config)
    const add = (output: Output, label: string, more: Partial<Choice>) => {
      const operand: Operand = { type: 'indicator', id: meta.id, params, output: output.id, label: label.slice(0, 100) }
      const key = keyOf(operand)
      if (!out.has(key)) out.set(key, { key, label, operand, scale: 'signal', levels: [], ...more })
    }
    // What the author meant for alerts comes first.
    const signals = (['alert', 'mark'] as const).flatMap((plot) => meta.outputs.filter((o) => o.plot === plot))
    // Authors often draw a sign and offer an alert for the same thing. The alert has its text.
    const twice = (o: Output) => o.plot === 'mark' && signals.some((s) => s.plot === 'alert' && s.name === o.name)
    for (const output of signals) {
      if (twice(output)) continue
      const signal = { message: output.message, order: script && ORDERS.includes(output.id) }
      add(output, `${name}: ${output.name}`, { group: name, name: output.name, signal })
    }
    for (const output of meta.outputs) {
      // Segments are levels of the past, such as old pivots.
      if (output.plot === 'segment' || !NUMBERS.has(output.plot)) continue
      // The main line of RSI is RSI, not "RSI 14 RSI".
      const label = meta.outputs.length > 1 && output.name !== meta.short ? `${name} ${output.name}` : name
      add(output, label, {
        scale: meta.pane === 'overlay' ? 'price' : `${meta.id} ${config.id}`,
        levels: meta.levels.map((l) => l.value),
        ...(script || signals.length > 0 ? { group: name, name: output.name } : {}),
      })
    }
  }
  return [...out.values()]
}

/** The list to choose from: what stands alone, then each indicator with everything it has. */
export function grouped(choices: readonly Choice[]): { alone: Choice[]; groups: [string, Choice[]][] } {
  const groups = new Map<string, Choice[]>()
  for (const c of choices) if (c.group) groups.set(c.group, [...(groups.get(c.group) ?? []), c])
  return { alone: choices.filter((c) => !c.group), groups: [...groups] }
}

/** What is sent when the person writes nothing. */
export const usualMessage = ({ operand, signal }: Choice): string =>
  signal?.message || (operand.type === 'indicator' && operand.output === SPOKEN ? 'The text that the script makes' : '')

/** What the alert uses may no longer be on the chart, and must still be there to choose. */
export function withSaved(choices: Choice[], condition: Condition | undefined): Choice[] {
  const out = [...choices]
  if (!condition) return out
  const sides = [condition.left, condition.right]
  for (const o of sides) {
    const key = keyOf(o)
    if (o.type === 'level' || out.some((c) => c.key === key)) continue
    const name = o.type === 'price' ? 'Price' : o.label
    const signal = condition.type === 'compare' && condition.op === 'appears' ? { signal: { message: '', order: false } } : {}
    out.push({ key, label: name.charAt(0).toUpperCase() + name.slice(1), operand: o, scale: 'saved', levels: [], ...signal })
  }
  return out
}

export function targetsFor(left: Choice, choices: readonly Choice[]): Choice[] {
  return choices.filter((c) => c.key !== left.key && c.key !== PRICE.key && !c.signal && (c.scale === left.scale || c.scale === 'saved'))
}

/** Accepts 97500, 97,500.5 and 97500,5. */
export function readNumber(text: string): number | null {
  const t = text.trim().replace(/[\s\u00a0]/g, '')
  const plain = /^-?\d{1,3}(,\d{3})+(\.\d+)?$/.test(t) ? t.replaceAll(',', '') : t.replace(',', '.')
  if (!/^-?(\d+\.?\d*|\.\d+)$/.test(plain)) return null
  const n = Number(plain)
  return Number.isFinite(n) ? n : null
}

export function conditionOf(left: Operand, trigger: Trigger, right: Operand): Condition {
  return trigger === 'above' || trigger === 'below'
    ? { type: 'compare', op: trigger, left, right }
    : { type: 'cross', direction: trigger, left, right }
}
export const appears = (signal: Operand): Condition => ({ type: 'compare', op: 'appears', left: signal, right: { type: 'level', value: 0 } })
export const triggerOf = (c: Condition): Trigger => (c.type === 'cross' ? c.direction : c.op === 'appears' ? 'any' : c.op)

function words(o: Operand, tick: number | undefined): string {
  if (o.type === 'price') return 'price'
  if (o.type === 'level') return tick === undefined ? String(o.value) : formatPrice(o.value, tick)
  return o.label
}

/** "Crosses above 50,000", "RSI 14 is below 30": the row of an alert in the list. */
export function sentence(alert: Pick<Alert, 'condition'>, tick?: number): string {
  const { condition } = alert
  const { left, right } = condition
  if (condition.type === 'compare' && condition.op === 'appears') return words(left, undefined)
  const verb = TRIGGERS.find(([t]) => t === triggerOf(condition))![1]
  const priced = left.type === 'price'
  const ending = right.type === 'level' && priced ? words(right, tick ?? guessTick(right.value)) : words(right, undefined)
  const text = priced ? `${verb} ${ending}` : `${words(left, tick)} ${verb} ${ending}`
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** What one press of minus or plus moves a price by: a round figure near a thousandth of it. */
export function stepOf(price: number, tick: number): number {
  const raw = Math.abs(price) / 1000
  if (!(raw > 0)) return tick
  const unit = 10 ** Math.floor(Math.log10(raw))
  const size = raw / unit
  return Math.max(tick, (size < 1.5 ? 1 : size < 3.5 ? 2 : size < 7.5 ? 5 : 10) * unit)
}

/** How far a level stands from the price, in words. */
export function awayFrom(level: number, price: number): string {
  const share = level / price - 1
  if (!Number.isFinite(share)) return ''
  if (Math.abs(share) < 0.0005) return 'at the price now'
  const size = Math.abs(share * 100)
  return `${size.toFixed(size < 100 ? 1 : 0)}% ${share > 0 ? 'above' : 'below'} the price now`
}

/** How close the price has come to a level, from 0 (a tenth away or more) to 1. */
export function closeness(level: number, price: number): number {
  const share = Math.abs(level / price - 1)
  return Number.isFinite(share) ? Math.max(0, 1 - share / 0.1) : 0
}
