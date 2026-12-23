import { labelOf, settingsOf, type IndicatorConfig } from '../indicators/config'
import { NUMBERS, type Meta } from '../indicators/types'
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

/** Every line of the indicators on a chart. Two copies with the same settings are one line. */
export function indicatorChoices(configs: readonly IndicatorConfig[], find: (kind: string) => Meta | undefined): Choice[] {
  const out = new Map<string, Choice>()
  for (const config of configs) {
    const meta = find(config.kind)
    // The server does not run scripts yet.
    if (!meta || meta.group === 'script') continue
    const name = labelOf(meta, config)
    for (const output of meta.outputs) {
      // Segments are levels of the past, such as old pivots.
      if (output.plot === 'segment' || !NUMBERS.has(output.plot)) continue
      // The main line of RSI is RSI, not "RSI 14 RSI".
      const label = meta.outputs.length > 1 && output.name !== meta.short ? `${name} ${output.name}` : name
      const operand: Operand = { type: 'indicator', id: meta.id, params: settingsOf(meta, config), output: output.id, label }
      const key = keyOf(operand)
      if (out.has(key)) continue
      out.set(key, {
        key,
        label,
        operand,
        scale: meta.pane === 'overlay' ? 'price' : `${meta.id} ${config.id}`,
        levels: meta.levels.map((l) => l.value),
      })
    }
  }
  return [...out.values()]
}

/** What the alert uses may no longer be on the chart, and must still be there to choose. */
export function withSaved(choices: Choice[], condition: Condition | undefined): Choice[] {
  const out = [...choices]
  if (!condition) return out
  const sides = [condition.left, condition.right]
  for (const o of sides) {
    const key = keyOf(o)
    if (o.type === 'level' || out.some((c) => c.key === key)) continue
    const name = o.type === 'price' ? 'Price' : o.label
    out.push({ key, label: name.charAt(0).toUpperCase() + name.slice(1), operand: o, scale: 'saved', levels: [] })
  }
  return out
}

export function targetsFor(left: Choice, choices: readonly Choice[]): Choice[] {
  return choices.filter((c) => c.key !== left.key && c.key !== PRICE.key && (c.scale === left.scale || c.scale === 'saved'))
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
export const triggerOf = (c: Condition): Trigger => (c.type === 'cross' ? c.direction : c.op)

function words(o: Operand, tick: number | undefined): string {
  if (o.type === 'price') return 'price'
  if (o.type === 'level') return tick === undefined ? String(o.value) : formatPrice(o.value, tick)
  return o.label
}

/** "Crosses above 50,000", "RSI 14 is below 30": the row of an alert in the list. */
export function sentence(alert: Pick<Alert, 'condition'>, tick?: number): string {
  const { condition } = alert
  const { left, right } = condition
  const verb = TRIGGERS.find(([t]) => t === triggerOf(condition))![1]
  const priced = left.type === 'price'
  const ending = right.type === 'level' && priced ? words(right, tick ?? guessTick(right.value)) : words(right, undefined)
  const text = priced ? `${verb} ${ending}` : `${words(left, tick)} ${verb} ${ending}`
  return text.charAt(0).toUpperCase() + text.slice(1)
}
