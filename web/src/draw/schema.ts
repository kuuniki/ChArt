import { KINDS, type Drawing, type Kind, type LineLook, type Point, type Weight } from './types'

export const MAX_DRAWINGS = 500
export const MAX_BRUSH_POINTS = 300
export const MAX_TEXT = 500
/** Kept under the server's 256 KB limit for one state value. */
export const MAX_BYTES = 240 * 1024

const POINTS: Record<Kind, number> = {
  trend: 2,
  ray: 2,
  extended: 2,
  hline: 1,
  hray: 1,
  vline: 1,
  channel: 3,
  rect: 2,
  fib: 2,
  fibext: 3,
  // Entry; then target and stop, which share the right edge's time.
  long: 3,
  short: 3,
  measure: 2,
  text: 1,
  arrow: 2,
  brush: -1,
}
/** Points stored for a kind; -1 means "two or more". */
export const pointCount = (kind: Kind): number => POINTS[kind]

const LOOKS: readonly LineLook[] = ['solid', 'dashed', 'dotted']
/** Years 1 to 9999, which is what `Date` and the formatters handle without surprises. */
const MIN_TIME = -62135596800
const MAX_TIME = 253402300799

/**
 * The colours that a drawing could be given before the palette was spread out, and the one that took the place of
 * each. A saved drawing follows, or old and new ones would sit side by side, nearly alike.
 */
const FORMER: Readonly<Record<string, string>> = {
  '#6fb1e0': '#3790c9',
  '#4fc4b4': '#49d6f6',
  '#f0d264': '#e8b84a',
  '#f08c4a': '#c47901',
  '#b98af0': '#b095ff',
}
/** The colour that every drawing started in then. A Fibonacci tool saved in it never had one chosen. */
const FORMER_FIRST = '#6fb1e0'

type Obj = Record<string, unknown>
const isObj = (x: unknown): x is Obj => typeof x === 'object' && x !== null && !Array.isArray(x)

const isPoint = (x: unknown): x is Point => {
  if (!isObj(x)) return false
  const { time, price } = x
  return (
    typeof time === 'number' && time >= MIN_TIME && time <= MAX_TIME && typeof price === 'number' && Math.abs(price) < 1e15
  )
}

/** A saved drawing, or null when any part of it is damaged or from a newer version of the app. */
export function readDrawing(x: unknown): Drawing | null {
  if (!isObj(x)) return null
  const { id, kind, points, style, text, locked, hidden } = x
  if (typeof id !== 'string' || !/^[\w-]{1,64}$/.test(id) || !KINDS.includes(kind as Kind)) return null
  if (!Array.isArray(points) || !points.every(isPoint)) return null
  const count = POINTS[kind as Kind]
  if (count < 0 ? points.length < 2 || points.length > MAX_BRUSH_POINTS : points.length !== count) return null
  if (!isObj(style) || typeof style['color'] !== 'string' || !/^#[0-9a-f]{6}$/i.test(style['color'])) return null
  if (![1, 2, 3, 4].includes(style['width'] as Weight) || !LOOKS.includes(style['line'] as LineLook)) return null
  if (typeof text !== 'string' || text.length > MAX_TEXT || typeof locked !== 'boolean' || typeof hidden !== 'boolean') return null
  if (style['many'] !== undefined && typeof style['many'] !== 'boolean') return null
  // Fields this version does not know stay, so that an old device does not erase what a new one saved.
  const was = style['color'].toLowerCase()
  const now = FORMER[was]
  if (!now) return x as unknown as Drawing
  const levelled = kind === 'fib' || kind === 'fibext'
  const many = levelled && style['many'] === undefined && was === FORMER_FIRST
  return { ...x, style: { ...style, color: now, ...(many ? { many: true } : {}) } } as unknown as Drawing
}
