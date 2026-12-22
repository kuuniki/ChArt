import { DOC_VERSION, KINDS, type Drawing, type DrawingDoc, type Kind, type LineLook, type Point, type Weight } from './types'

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

export type Parsed = { ok: true; doc: DrawingDoc } | { ok: false; error: string }

class Malformed extends Error {}
const need = (condition: boolean, message: string): void => {
  if (!condition) throw new Malformed(message)
}
type Obj = Record<string, unknown>
function object(x: unknown, where: string): Obj {
  need(typeof x === 'object' && x !== null && !Array.isArray(x), `${where} is not an object`)
  return x as Obj
}

function point(x: unknown, where: string): Point {
  const { time, price } = object(x, where)
  need(typeof time === 'number' && Number.isFinite(time) && time >= MIN_TIME && time <= MAX_TIME, `${where} has a bad time`)
  need(typeof price === 'number' && Number.isFinite(price) && Math.abs(price) < 1e15, `${where} has a bad price`)
  return { time: time as number, price: price as number }
}

function drawing(x: unknown, where: string): Drawing {
  const d = object(x, where)
  need(typeof d['id'] === 'string' && /^[\w-]{1,64}$/.test(d['id']), `${where} has a bad id`)
  need(KINDS.includes(d['kind'] as Kind), `${where} has an unknown kind`)
  const kind = d['kind'] as Kind
  const raw = d['points']
  if (!Array.isArray(raw)) throw new Malformed(`${where} has no points`)
  const count = POINTS[kind]
  need(
    count < 0 ? raw.length >= 2 && raw.length <= MAX_BRUSH_POINTS : raw.length === count,
    `${where} has the wrong number of points`,
  )
  const style = object(d['style'], `${where} style`)
  need(typeof style['color'] === 'string' && /^#[0-9a-f]{6}$/i.test(style['color']), `${where} has a bad colour`)
  need([1, 2, 3, 4].includes(style['width'] as number), `${where} has a bad width`)
  need(LOOKS.includes(style['line'] as LineLook), `${where} has a bad line style`)
  need(typeof d['text'] === 'string' && d['text'].length <= MAX_TEXT, `${where} has bad text`)
  need(typeof d['locked'] === 'boolean' && typeof d['hidden'] === 'boolean', `${where} has bad flags`)
  return {
    id: d['id'] as string,
    kind,
    points: raw.map((p, i) => point(p, `${where} point ${i + 1}`)),
    style: {
      color: (style['color'] as string).toLowerCase(),
      width: style['width'] as Weight,
      line: style['line'] as LineLook,
    },
    text: d['text'] as string,
    locked: d['locked'] as boolean,
    hidden: d['hidden'] as boolean,
  }
}

/**
 * Checks everything and copies only known fields. One bad drawing rejects the whole document, so a
 * damaged or newer file is reported instead of being silently saved back with parts missing.
 */
export function parseDoc(input: unknown, symbol?: string): Parsed {
  try {
    const d = object(input, 'The document')
    need(d['version'] === DOC_VERSION, `Unsupported drawings version: ${String(d['version'])}`)
    need(typeof d['symbol'] === 'string' && d['symbol'].length > 0 && d['symbol'].length <= 100, 'The document has a bad symbol')
    need(symbol === undefined || d['symbol'] === symbol, `These drawings belong to ${String(d['symbol'])}`)
    const raw = d['drawings']
    if (!Array.isArray(raw)) throw new Malformed('The document has no list of drawings')
    need(raw.length <= MAX_DRAWINGS, `More than ${MAX_DRAWINGS} drawings`)
    const drawings = raw.map((x, i) => drawing(x, `Drawing ${i + 1}`))
    need(new Set(drawings.map((x) => x.id)).size === drawings.length, 'Two drawings share an id')
    return { ok: true, doc: { version: DOC_VERSION, symbol: d['symbol'] as string, drawings } }
  } catch (error) {
    if (error instanceof Malformed) return { ok: false, error: error.message }
    throw error
  }
}

export function parseDocText(text: string, symbol?: string): Parsed {
  let raw: unknown
  try {
    raw = JSON.parse(text)
  } catch {
    return { ok: false, error: 'The document is not JSON' }
  }
  return parseDoc(raw, symbol)
}

export const emptyDoc = (symbol: string): DrawingDoc => ({ version: DOC_VERSION, symbol, drawings: [] })

/** `crypto.randomUUID` is missing on plain http, so this uses the part that always exists. */
export function newId(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, '0')).join('')
}
